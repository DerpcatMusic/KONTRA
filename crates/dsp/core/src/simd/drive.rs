//! Runtime-dispatched SIMD kernels for 2x oversampled saturation, waveshaping,
//! overdrive, and dry/wet blending (`Shaper`, `ColorSat`, `AmpStack`, `Overdrive`).
//!
//! Each kernel is written once over fixed lane arrays and compiled per CPU tier
//! via [`moose_simd::vectorize`] (SSE2, SSE4.2, AVX2+FMA, AVX-512 on x86_64;
//! NEON+FMA on AArch64; scalar elsewhere).

use std::f32::consts::{LN_2, LOG2_E};

use moose_simd::{Tier, Vectorize, tier, vectorize};

use crate::halfband::Lanes;
use crate::{Halfband, flush_f32};

// ============================================================================
// Lane math primitives (inlined into `moose_simd::vectorize` kernels)
// ============================================================================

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

/// Branchless auto-vectorizing `tanh(x)` (`< 5e-7` max error, handles `±inf`
/// and `NaN` cleanly without `libm`). Strict IEEE `+`/`-` is used for the
/// `ROUND`/`POW2` bit trick so LLVM never reassociates `(z + ROUND) - ROUND`.
#[inline(always)]
fn fast_tanh_elem(xi: f32) -> f32 {
    const NEG_TWO_LOG2_E: f32 = -2.0 * LOG2_E;
    const ROUND: f32 = 12_582_912.0;
    const POW2: f32 = ROUND + 127.0;
    let abs_x = xi.abs();
    let ax = if abs_x < 9.5 { abs_x } else { 9.5 };
    let z = ax.algebraic_mul(NEG_TWO_LOG2_E);
    let n_f = (z + ROUND) - ROUND;
    let f = z - n_f;
    let f2 = f.algebraic_mul(f);
    let f4 = f2.algebraic_mul(f2);
    let p01 = f.algebraic_mul(LN_2).algebraic_add(1.0);
    let p23 = f.algebraic_mul(0.055_504_11).algebraic_add(0.240_226_5);
    let p45 = f
        .algebraic_mul(0.001_333_355_8)
        .algebraic_add(0.009_618_129);
    let p456 = f2.algebraic_mul(0.000_154_035_3).algebraic_add(p45);
    let p0123 = f2.algebraic_mul(p23).algebraic_add(p01);
    let poly = f4.algebraic_mul(p456).algebraic_add(p0123);
    let exp_bits = (n_f + POW2).to_bits().wrapping_shl(23);
    let e = poly.algebraic_mul(f32::from_bits(exp_bits));
    let res = 1.0f32.algebraic_sub(e) / 1.0f32.algebraic_add(e);
    res.copysign(xi)
}

#[inline(always)]
fn clip_hard_lanes<const L: usize>(u: [f32; L], amt: [f32; L]) -> [f32; L] {
    let mut out = [0.0f32; L];
    for i in 0..L {
        let ui = u[i];
        let a = ui.algebraic_mul(amt[i]).abs();
        let m = if a < 1.0 { a } else { 1.0 };
        let y = m.algebraic_mul(2.0f32.algebraic_sub(m));
        out[i] = y.copysign(ui);
    }
    out
}

#[inline(always)]
fn clip_soft_lanes<const L: usize>(u: [f32; L], amt: [f32; L], dry: [f32; L]) -> [f32; L] {
    let mut out = [0.0f32; L];
    for i in 0..L {
        let ui = u[i];
        let a = ui.abs();
        let m = if a < 1.0 { a } else { 1.0 };
        let bent = m.algebraic_mul(2.0f32.algebraic_sub(m)).copysign(u[i]);
        out[i] = amt[i]
            .algebraic_mul(bent)
            .algebraic_add(dry[i].algebraic_mul(ui));
    }
    out
}

// ============================================================================
// Halfband Specialized & Multi-Voice SoA Kernels
// ============================================================================

trait BatchShaper<const L: usize> {
    /// Set `true` for register-heavy nonlinearities (`tanh`) so `process_batch`
    /// runs 3-pass chunking (upsample -> shape -> downsample) with zero ZMM spills
    /// and full `vdivps` latency overlap across chunked samples.
    const NEEDS_CHUNK: bool = false;
    fn shape_lane(&self, u: f32, l: usize) -> f32;
}

struct IdentityOp;
impl<const L: usize> BatchShaper<L> for IdentityOp {
    #[inline(always)]
    fn shape_lane(&self, u: f32, _l: usize) -> f32 {
        u
    }
}

struct TanhOp<const L: usize>([f32; L]);
impl<const L: usize> BatchShaper<L> for TanhOp<L> {
    const NEEDS_CHUNK: bool = true;
    #[inline(always)]
    fn shape_lane(&self, u: f32, l: usize) -> f32 {
        fast_tanh_elem(u.algebraic_mul(self.0[l]))
    }
}

struct ClipHardOp<const L: usize>([f32; L]);
impl<const L: usize> BatchShaper<L> for ClipHardOp<L> {
    #[inline(always)]
    fn shape_lane(&self, u: f32, l: usize) -> f32 {
        let a = u.algebraic_mul(self.0[l]).abs();
        let m = if a < 1.0 { a } else { 1.0 };
        m.algebraic_mul(2.0f32.algebraic_sub(m)).copysign(u)
    }
}

struct ClipSoftOp<const L: usize> {
    amt: [f32; L],
    dry: [f32; L],
}
impl<const L: usize> BatchShaper<L> for ClipSoftOp<L> {
    #[inline(always)]
    fn shape_lane(&self, u: f32, l: usize) -> f32 {
        let a = u.abs();
        let m = if a < 1.0 { a } else { 1.0 };
        let bent = m.algebraic_mul(2.0f32.algebraic_sub(m)).copysign(u);
        self.amt[l]
            .algebraic_mul(bent)
            .algebraic_add(self.dry[l].algebraic_mul(u))
    }
}

struct ClipMixedOp<const L: usize> {
    amt: [f32; L],
    dry: [f32; L],
}
impl<const L: usize> BatchShaper<L> for ClipMixedOp<L> {
    #[inline(always)]
    fn shape_lane(&self, u: f32, l: usize) -> f32 {
        let amt = self.amt[l];
        let ah = u.algebraic_mul(amt).abs();
        let mh = if ah < 1.0 { ah } else { 1.0 };
        let yh = mh.algebraic_mul(2.0f32.algebraic_sub(mh)).copysign(u);
        let a = u.abs();
        let ms = if a < 1.0 { a } else { 1.0 };
        let bent = ms.algebraic_mul(2.0f32.algebraic_sub(ms)).copysign(u);
        let ys = amt
            .algebraic_mul(bent)
            .algebraic_add(self.dry[l].algebraic_mul(u));
        if amt >= 1.0 { yh } else { ys }
    }
}

trait BatchSliced<const L: usize> {
    fn load(&self, i: usize) -> [f32; L];
    fn store(&mut self, i: usize, out: [f32; L]);
}

impl BatchSliced<8>
    for (
        &mut [[f32; 2]],
        &mut [[f32; 2]],
        &mut [[f32; 2]],
        &mut [[f32; 2]],
    )
{
    #[inline(always)]
    fn load(&self, i: usize) -> [f32; 8] {
        [
            self.0[i][0],
            self.0[i][1],
            self.1[i][0],
            self.1[i][1],
            self.2[i][0],
            self.2[i][1],
            self.3[i][0],
            self.3[i][1],
        ]
    }

    #[inline(always)]
    fn store(&mut self, i: usize, o: [f32; 8]) {
        self.0[i] = [o[0], o[1]];
        self.1[i] = [o[2], o[3]];
        self.2[i] = [o[4], o[5]];
        self.3[i] = [o[6], o[7]];
    }
}

impl BatchSliced<16>
    for (
        &mut [[f32; 2]],
        &mut [[f32; 2]],
        &mut [[f32; 2]],
        &mut [[f32; 2]],
        &mut [[f32; 2]],
        &mut [[f32; 2]],
        &mut [[f32; 2]],
        &mut [[f32; 2]],
    )
{
    #[inline(always)]
    fn load(&self, i: usize) -> [f32; 16] {
        [
            self.0[i][0],
            self.0[i][1],
            self.1[i][0],
            self.1[i][1],
            self.2[i][0],
            self.2[i][1],
            self.3[i][0],
            self.3[i][1],
            self.4[i][0],
            self.4[i][1],
            self.5[i][0],
            self.5[i][1],
            self.6[i][0],
            self.6[i][1],
            self.7[i][0],
            self.7[i][1],
        ]
    }

    #[inline(always)]
    fn store(&mut self, i: usize, o: [f32; 16]) {
        self.0[i] = [o[0], o[1]];
        self.1[i] = [o[2], o[3]];
        self.2[i] = [o[4], o[5]];
        self.3[i] = [o[6], o[7]];
        self.4[i] = [o[8], o[9]];
        self.5[i] = [o[10], o[11]];
        self.6[i] = [o[12], o[13]];
        self.7[i] = [o[14], o[15]];
    }
}

trait BatchIo<const L: usize> {
    type Sliced<'a>: BatchSliced<L>
    where
        Self: 'a;

    fn min_len(&self) -> usize;
    fn slice_to(&mut self, n: usize) -> Self::Sliced<'_>;
}

impl BatchIo<8> for [&mut [[f32; 2]]; 4] {
    type Sliced<'a>
        = (
        &'a mut [[f32; 2]],
        &'a mut [[f32; 2]],
        &'a mut [[f32; 2]],
        &'a mut [[f32; 2]],
    )
    where
        Self: 'a;

    #[inline(always)]
    fn min_len(&self) -> usize {
        self[0]
            .len()
            .min(self[1].len())
            .min(self[2].len())
            .min(self[3].len())
    }

    #[inline(always)]
    fn slice_to(&mut self, n: usize) -> Self::Sliced<'_> {
        let [b0, b1, b2, b3] = self;
        (&mut b0[..n], &mut b1[..n], &mut b2[..n], &mut b3[..n])
    }
}

impl BatchIo<16> for [&mut [[f32; 2]]; 8] {
    type Sliced<'a>
        = (
        &'a mut [[f32; 2]],
        &'a mut [[f32; 2]],
        &'a mut [[f32; 2]],
        &'a mut [[f32; 2]],
        &'a mut [[f32; 2]],
        &'a mut [[f32; 2]],
        &'a mut [[f32; 2]],
        &'a mut [[f32; 2]],
    )
    where
        Self: 'a;

    #[inline(always)]
    fn min_len(&self) -> usize {
        self[0]
            .len()
            .min(self[1].len())
            .min(self[2].len())
            .min(self[3].len())
            .min(self[4].len())
            .min(self[5].len())
            .min(self[6].len())
            .min(self[7].len())
    }

    #[inline(always)]
    fn slice_to(&mut self, n: usize) -> Self::Sliced<'_> {
        let [b0, b1, b2, b3, b4, b5, b6, b7] = self;
        (
            &mut b0[..n],
            &mut b1[..n],
            &mut b2[..n],
            &mut b3[..n],
            &mut b4[..n],
            &mut b5[..n],
            &mut b6[..n],
            &mut b7[..n],
        )
    }
}

#[inline]
fn process_batch<const V: usize, const L: usize, Op: BatchShaper<L>>(
    hbs: [&mut Halfband; V],
    io: [&mut [[f32; 2]]; V],
    op: Op,
) where
    for<'a> [&'a mut [[f32; 2]]; V]: BatchIo<L>,
{
    struct Work<'a, const V: usize, const L: usize, Op> {
        hbs: [&'a mut Halfband; V],
        io: [&'a mut [[f32; 2]]; V],
        op: Op,
    }
    impl<const V: usize, const L: usize, Op: BatchShaper<L>> Vectorize for Work<'_, V, L, Op>
    where
        for<'a> [&'a mut [[f32; 2]]; V]: BatchIo<L>,
    {
        type Output = ();
        #[inline(always)]
        fn run(mut self) {
            let n = self.io.min_len();
            if n == 0 {
                return;
            }
            let mut sliced = self.io.slice_to(n);

            let load_c = |hbs: &[&mut Halfband; V], p: usize, off: usize| -> [f32; L] {
                let mut out = [0.0f32; L];
                for v in 0..V {
                    out[v * 2] = hbs[v].coefs[p][off];
                    out[v * 2 + 1] = hbs[v].coefs[p][off + 1];
                }
                out
            };
            let load_st = |hbs: &[&mut Halfband; V],
                           down: bool,
                           p: usize,
                           xy: usize,
                           br: usize|
             -> [f32; L] {
                let mut out = [0.0f32; L];
                let off = br * 2;
                for v in 0..V {
                    let arr = if down { &hbs[v].down } else { &hbs[v].up };
                    out[v * 2] = arr[p][xy][off];
                    out[v * 2 + 1] = arr[p][xy][off + 1];
                }
                out
            };

            let ca0 = load_c(&self.hbs, 0, 0);
            let ca1 = load_c(&self.hbs, 1, 0);
            let ca2 = load_c(&self.hbs, 2, 0);
            let cb0 = load_c(&self.hbs, 0, 2);
            let cb1 = load_c(&self.hbs, 1, 2);
            let cb2 = load_c(&self.hbs, 2, 2);

            let mut uxa0 = load_st(&self.hbs, false, 0, 0, 0);
            let mut uxa1 = load_st(&self.hbs, false, 1, 0, 0);
            let mut uxa2 = load_st(&self.hbs, false, 2, 0, 0);
            let mut uya0 = load_st(&self.hbs, false, 0, 1, 0);
            let mut uya1 = load_st(&self.hbs, false, 1, 1, 0);
            let mut uya2 = load_st(&self.hbs, false, 2, 1, 0);
            let mut uxb0 = load_st(&self.hbs, false, 0, 0, 1);
            let mut uxb1 = load_st(&self.hbs, false, 1, 0, 1);
            let mut uxb2 = load_st(&self.hbs, false, 2, 0, 1);
            let mut uyb0 = load_st(&self.hbs, false, 0, 1, 1);
            let mut uyb1 = load_st(&self.hbs, false, 1, 1, 1);
            let mut uyb2 = load_st(&self.hbs, false, 2, 1, 1);

            let mut dxa0 = load_st(&self.hbs, true, 0, 0, 0);
            let mut dxa1 = load_st(&self.hbs, true, 1, 0, 0);
            let mut dxa2 = load_st(&self.hbs, true, 2, 0, 0);
            let mut dya0 = load_st(&self.hbs, true, 0, 1, 0);
            let mut dya1 = load_st(&self.hbs, true, 1, 1, 0);
            let mut dya2 = load_st(&self.hbs, true, 2, 1, 0);
            let mut dxb0 = load_st(&self.hbs, true, 0, 0, 1);
            let mut dxb1 = load_st(&self.hbs, true, 1, 0, 1);
            let mut dxb2 = load_st(&self.hbs, true, 2, 0, 1);
            let mut dyb0 = load_st(&self.hbs, true, 0, 1, 1);
            let mut dyb1 = load_st(&self.hbs, true, 1, 1, 1);
            let mut dyb2 = load_st(&self.hbs, true, 2, 1, 1);

            if Op::NEEDS_CHUNK && L >= 16 {
                const CHUNK: usize = 8;
                let mut ua_buf = [[0.0f32; L]; CHUNK];
                let mut ub_buf = [[0.0f32; L]; CHUNK];
                let mut off = 0;
                while off < n {
                    let c = (n - off).min(CHUNK);
                    for k in 0..c {
                        let vin = sliced.load(off + k);
                        let mut ua_k = [0.0f32; L];
                        let mut ub_k = [0.0f32; L];
                        for l in 0..L {
                            let x = vin[l];
                            let t0 = x
                                .algebraic_sub(uya0[l])
                                .algebraic_mul(ca0[l])
                                .algebraic_add(uxa0[l]);
                            uxa0[l] = x;
                            uya0[l] = t0;
                            let t1 = t0
                                .algebraic_sub(uya1[l])
                                .algebraic_mul(ca1[l])
                                .algebraic_add(uxa1[l]);
                            uxa1[l] = t0;
                            uya1[l] = t1;
                            let ua = t1
                                .algebraic_sub(uya2[l])
                                .algebraic_mul(ca2[l])
                                .algebraic_add(uxa2[l]);
                            uxa2[l] = t1;
                            uya2[l] = ua;
                            ua_k[l] = ua;

                            let t0 = x
                                .algebraic_sub(uyb0[l])
                                .algebraic_mul(cb0[l])
                                .algebraic_add(uxb0[l]);
                            uxb0[l] = x;
                            uyb0[l] = t0;
                            let t1 = t0
                                .algebraic_sub(uyb1[l])
                                .algebraic_mul(cb1[l])
                                .algebraic_add(uxb1[l]);
                            uxb1[l] = t0;
                            uyb1[l] = t1;
                            let ub = t1
                                .algebraic_sub(uyb2[l])
                                .algebraic_mul(cb2[l])
                                .algebraic_add(uxb2[l]);
                            uxb2[l] = t1;
                            uyb2[l] = ub;
                            ub_k[l] = ub;
                        }
                        ua_buf[k] = ua_k;
                        ub_buf[k] = ub_k;
                    }
                    for k in 0..c {
                        for l in 0..L {
                            ua_buf[k][l] = self.op.shape_lane(ua_buf[k][l], l);
                        }
                    }
                    for k in 0..c {
                        for l in 0..L {
                            ub_buf[k][l] = self.op.shape_lane(ub_buf[k][l], l);
                        }
                    }
                    for k in 0..c {
                        let sa_k = ua_buf[k];
                        let sb_k = ub_buf[k];
                        let mut out = [0.0f32; L];
                        for l in 0..L {
                            let sb = sb_k[l];
                            let t0 = sb
                                .algebraic_sub(dya0[l])
                                .algebraic_mul(ca0[l])
                                .algebraic_add(dxa0[l]);
                            dxa0[l] = sb;
                            dya0[l] = t0;
                            let t1 = t0
                                .algebraic_sub(dya1[l])
                                .algebraic_mul(ca1[l])
                                .algebraic_add(dxa1[l]);
                            dxa1[l] = t0;
                            dya1[l] = t1;
                            let da = t1
                                .algebraic_sub(dya2[l])
                                .algebraic_mul(ca2[l])
                                .algebraic_add(dxa2[l]);
                            dxa2[l] = t1;
                            dya2[l] = da;

                            let sa = sa_k[l];
                            let t0 = sa
                                .algebraic_sub(dyb0[l])
                                .algebraic_mul(cb0[l])
                                .algebraic_add(dxb0[l]);
                            dxb0[l] = sa;
                            dyb0[l] = t0;
                            let t1 = t0
                                .algebraic_sub(dyb1[l])
                                .algebraic_mul(cb1[l])
                                .algebraic_add(dxb1[l]);
                            dxb1[l] = t0;
                            dyb1[l] = t1;
                            let db = t1
                                .algebraic_sub(dyb2[l])
                                .algebraic_mul(cb2[l])
                                .algebraic_add(dxb2[l]);
                            dxb2[l] = t1;
                            dyb2[l] = db;

                            out[l] = 0.5f32.algebraic_mul(da.algebraic_add(db));
                        }
                        sliced.store(off + k, out);
                    }
                    off += c;
                }
            } else {
                for i in 0..n {
                    let vin = sliced.load(i);
                    let mut out = [0.0f32; L];
                    for l in 0..L {
                        let x = vin[l];
                        let t0 = x
                            .algebraic_sub(uya0[l])
                            .algebraic_mul(ca0[l])
                            .algebraic_add(uxa0[l]);
                        uxa0[l] = x;
                        uya0[l] = t0;
                        let t1 = t0
                            .algebraic_sub(uya1[l])
                            .algebraic_mul(ca1[l])
                            .algebraic_add(uxa1[l]);
                        uxa1[l] = t0;
                        uya1[l] = t1;
                        let ua = t1
                            .algebraic_sub(uya2[l])
                            .algebraic_mul(ca2[l])
                            .algebraic_add(uxa2[l]);
                        uxa2[l] = t1;
                        uya2[l] = ua;

                        let t0 = x
                            .algebraic_sub(uyb0[l])
                            .algebraic_mul(cb0[l])
                            .algebraic_add(uxb0[l]);
                        uxb0[l] = x;
                        uyb0[l] = t0;
                        let t1 = t0
                            .algebraic_sub(uyb1[l])
                            .algebraic_mul(cb1[l])
                            .algebraic_add(uxb1[l]);
                        uxb1[l] = t0;
                        uyb1[l] = t1;
                        let ub = t1
                            .algebraic_sub(uyb2[l])
                            .algebraic_mul(cb2[l])
                            .algebraic_add(uxb2[l]);
                        uxb2[l] = t1;
                        uyb2[l] = ub;

                        let sa = self.op.shape_lane(ua, l);
                        let sb = self.op.shape_lane(ub, l);

                        let t0 = sb
                            .algebraic_sub(dya0[l])
                            .algebraic_mul(ca0[l])
                            .algebraic_add(dxa0[l]);
                        dxa0[l] = sb;
                        dya0[l] = t0;
                        let t1 = t0
                            .algebraic_sub(dya1[l])
                            .algebraic_mul(ca1[l])
                            .algebraic_add(dxa1[l]);
                        dxa1[l] = t0;
                        dya1[l] = t1;
                        let da = t1
                            .algebraic_sub(dya2[l])
                            .algebraic_mul(ca2[l])
                            .algebraic_add(dxa2[l]);
                        dxa2[l] = t1;
                        dya2[l] = da;

                        let t0 = sa
                            .algebraic_sub(dyb0[l])
                            .algebraic_mul(cb0[l])
                            .algebraic_add(dxb0[l]);
                        dxb0[l] = sa;
                        dyb0[l] = t0;
                        let t1 = t0
                            .algebraic_sub(dyb1[l])
                            .algebraic_mul(cb1[l])
                            .algebraic_add(dxb1[l]);
                        dxb1[l] = t0;
                        dyb1[l] = t1;
                        let db = t1
                            .algebraic_sub(dyb2[l])
                            .algebraic_mul(cb2[l])
                            .algebraic_add(dxb2[l]);
                        dxb2[l] = t1;
                        dyb2[l] = db;

                        out[l] = 0.5f32.algebraic_mul(da.algebraic_add(db));
                    }
                    sliced.store(i, out);
                }
            }

            let store_st = |hbs: &mut [&mut Halfband; V],
                            down: bool,
                            p: usize,
                            xy: usize,
                            br: usize,
                            val: [f32; L]| {
                let off = br * 2;
                for v in 0..V {
                    let dst = if down {
                        &mut hbs[v].down
                    } else {
                        &mut hbs[v].up
                    };
                    dst[p][xy][off] = val[v * 2];
                    dst[p][xy][off + 1] = val[v * 2 + 1];
                }
            };
            store_st(&mut self.hbs, false, 0, 0, 0, uxa0);
            store_st(&mut self.hbs, false, 1, 0, 0, uxa1);
            store_st(&mut self.hbs, false, 2, 0, 0, uxa2);
            store_st(&mut self.hbs, false, 0, 1, 0, uya0);
            store_st(&mut self.hbs, false, 1, 1, 0, uya1);
            store_st(&mut self.hbs, false, 2, 1, 0, uya2);
            store_st(&mut self.hbs, false, 0, 0, 1, uxb0);
            store_st(&mut self.hbs, false, 1, 0, 1, uxb1);
            store_st(&mut self.hbs, false, 2, 0, 1, uxb2);
            store_st(&mut self.hbs, false, 0, 1, 1, uyb0);
            store_st(&mut self.hbs, false, 1, 1, 1, uyb1);
            store_st(&mut self.hbs, false, 2, 1, 1, uyb2);
            store_st(&mut self.hbs, true, 0, 0, 0, dxa0);
            store_st(&mut self.hbs, true, 1, 0, 0, dxa1);
            store_st(&mut self.hbs, true, 2, 0, 0, dxa2);
            store_st(&mut self.hbs, true, 0, 1, 0, dya0);
            store_st(&mut self.hbs, true, 1, 1, 0, dya1);
            store_st(&mut self.hbs, true, 2, 1, 0, dya2);
            store_st(&mut self.hbs, true, 0, 0, 1, dxb0);
            store_st(&mut self.hbs, true, 1, 0, 1, dxb1);
            store_st(&mut self.hbs, true, 2, 0, 1, dxb2);
            store_st(&mut self.hbs, true, 0, 1, 1, dyb0);
            store_st(&mut self.hbs, true, 1, 1, 1, dyb1);
            store_st(&mut self.hbs, true, 2, 1, 1, dyb2);
            for h in &mut self.hbs {
                h.flush_states();
            }
        }
    }
    vectorize(Work { hbs, io, op });
}

#[inline]
fn process_clip_batch_n<const V: usize, const L: usize>(
    hbs: [&mut Halfband; V],
    io: [&mut [[f32; 2]]; V],
    amounts: [f32; V],
) where
    for<'a> [&'a mut [[f32; 2]]; V]: BatchIo<L>,
{
    let mut amt = [0.0f32; L];
    for v in 0..V {
        amt[v * 2] = amounts[v];
        amt[v * 2 + 1] = amounts[v];
    }
    if amounts.iter().all(|&a| a >= 1.0) {
        process_batch::<V, L, _>(hbs, io, ClipHardOp(amt));
    } else if amounts.iter().all(|&a| a < 1.0) {
        let mut dry = [0.0f32; L];
        for l in 0..L {
            dry[l] = 1.0 - amt[l];
        }
        process_batch::<V, L, _>(hbs, io, ClipSoftOp { amt, dry });
    } else {
        let mut dry = [0.0f32; L];
        for l in 0..L {
            dry[l] = 1.0 - amt[l];
        }
        process_batch::<V, L, _>(hbs, io, ClipMixedOp { amt, dry });
    }
}

impl Halfband {
    /// 4-voice SoA 2x oversampled soft clip (`amount` per voice).
    #[inline]
    pub fn process_clip_batch_4(hbs: [&mut Self; 4], io: [&mut [[f32; 2]]; 4], amounts: [f32; 4]) {
        process_clip_batch_n::<4, 8>(hbs, io, amounts);
    }

    /// 8-voice SoA 2x oversampled soft clip (`amount` per voice).
    /// Kept on original 16-lane AVX-512 kernel (generic 16-lane clip exceeds
    /// the +5% speed gate); non-AVX-512 tiers run 2x generic 4-voice SIMD.
    #[inline]
    pub fn process_clip_batch_8(hbs: [&mut Self; 8], io: [&mut [[f32; 2]]; 8], amounts: [f32; 8]) {
        #[cfg(target_arch = "x86_64")]
        if tier() == Tier::Avx512 {
            // SAFETY: `tier() == Tier::Avx512` verified avx512f/vl/dq/bw at runtime.
            unsafe { Self::process_clip_batch_8_avx512(hbs, io, amounts) };
            return;
        }
        let [h0, h1, h2, h3, h4, h5, h6, h7] = hbs;
        let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
        Self::process_clip_batch_4(
            [h0, h1, h2, h3],
            [b0, b1, b2, b3],
            [amounts[0], amounts[1], amounts[2], amounts[3]],
        );
        Self::process_clip_batch_4(
            [h4, h5, h6, h7],
            [b4, b5, b6, b7],
            [amounts[4], amounts[5], amounts[6], amounts[7]],
        );
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
    fn process_clip_batch_8_avx512(
        mut hbs: [&mut Self; 8],
        mut io: [&mut [[f32; 2]]; 8],
        amounts: [f32; 8],
    ) {
        use std::arch::x86_64::*;

        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if n == 0 {
            return;
        }
        let ca: [__m512; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                hbs[lane / 2].coefs[p][lane & 1]
            }))
        });
        let cb: [__m512; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                hbs[lane / 2].coefs[p][2 + (lane & 1)]
            }))
        });
        let load_st =
            |hbs: &[&mut Self; 8], down: bool, p: usize, xy: usize, br: usize| -> __m512 {
                unsafe {
                    std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                        let h = &hbs[lane / 2];
                        let arr = if down { &h.down } else { &h.up };
                        arr[p][xy][br * 2 + (lane & 1)]
                    }))
                }
            };
        let mut uxa = [
            load_st(&hbs, false, 0, 0, 0),
            load_st(&hbs, false, 1, 0, 0),
            load_st(&hbs, false, 2, 0, 0),
        ];
        let mut uya = [
            load_st(&hbs, false, 0, 1, 0),
            load_st(&hbs, false, 1, 1, 0),
            load_st(&hbs, false, 2, 1, 0),
        ];
        let mut uxb = [
            load_st(&hbs, false, 0, 0, 1),
            load_st(&hbs, false, 1, 0, 1),
            load_st(&hbs, false, 2, 0, 1),
        ];
        let mut uyb = [
            load_st(&hbs, false, 0, 1, 1),
            load_st(&hbs, false, 1, 1, 1),
            load_st(&hbs, false, 2, 1, 1),
        ];
        let mut dxa = [
            load_st(&hbs, true, 0, 0, 0),
            load_st(&hbs, true, 1, 0, 0),
            load_st(&hbs, true, 2, 0, 0),
        ];
        let mut dya = [
            load_st(&hbs, true, 0, 1, 0),
            load_st(&hbs, true, 1, 1, 0),
            load_st(&hbs, true, 2, 1, 0),
        ];
        let mut dxb = [
            load_st(&hbs, true, 0, 0, 1),
            load_st(&hbs, true, 1, 0, 1),
            load_st(&hbs, true, 2, 0, 1),
        ];
        let mut dyb = [
            load_st(&hbs, true, 0, 1, 1),
            load_st(&hbs, true, 1, 1, 1),
            load_st(&hbs, true, 2, 1, 1),
        ];

        let sign_mask = _mm512_set1_ps(-0.0);
        let one = _mm512_set1_ps(1.0);
        let two = _mm512_set1_ps(2.0);
        let half = _mm512_set1_ps(0.5);
        let v_amt: __m512 = unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| amounts[lane / 2]))
        };
        let v_dry = _mm512_sub_ps(one, v_amt);
        let hard_mask = _mm512_cmp_ps_mask::<_CMP_GE_OQ>(v_amt, one);
        let all_hard = amounts.iter().all(|&a| a >= 1.0);
        let all_soft = amounts.iter().all(|&a| a < 1.0);

        macro_rules! clip16 {
            ($u:expr) => {{
                let sign = _mm512_and_ps($u, sign_mask);
                if all_hard {
                    let m = _mm512_min_ps(_mm512_abs_ps(_mm512_mul_ps($u, v_amt)), one);
                    _mm512_or_ps(_mm512_mul_ps(m, _mm512_sub_ps(two, m)), sign)
                } else if all_soft {
                    let m = _mm512_min_ps(_mm512_abs_ps($u), one);
                    let bent = _mm512_or_ps(_mm512_mul_ps(m, _mm512_sub_ps(two, m)), sign);
                    _mm512_fmadd_ps(v_amt, bent, _mm512_mul_ps(v_dry, $u))
                } else {
                    let mh = _mm512_min_ps(_mm512_abs_ps(_mm512_mul_ps($u, v_amt)), one);
                    let yh = _mm512_or_ps(_mm512_mul_ps(mh, _mm512_sub_ps(two, mh)), sign);
                    let ms = _mm512_min_ps(_mm512_abs_ps($u), one);
                    let bent = _mm512_or_ps(_mm512_mul_ps(ms, _mm512_sub_ps(two, ms)), sign);
                    let ys = _mm512_fmadd_ps(v_amt, bent, _mm512_mul_ps(v_dry, $u));
                    _mm512_mask_blend_ps(hard_mask, ys, yh)
                }
            }};
        }

        let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
        for i in 0..n {
            let x: __m512 = unsafe {
                std::mem::transmute([
                    b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
                    b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
                ])
            };
            let mut ua = x;
            let mut ub = x;
            for p in 0..3 {
                let ta = _mm512_fmadd_ps(_mm512_sub_ps(ua, uya[p]), ca[p], uxa[p]);
                uxa[p] = ua;
                uya[p] = ta;
                ua = ta;
                let tb = _mm512_fmadd_ps(_mm512_sub_ps(ub, uyb[p]), cb[p], uxb[p]);
                uxb[p] = ub;
                uyb[p] = tb;
                ub = tb;
            }
            let sa = clip16!(ua);
            let sb = clip16!(ub);
            let mut da = sb;
            let mut db = sa;
            for p in 0..3 {
                let ta = _mm512_fmadd_ps(_mm512_sub_ps(da, dya[p]), ca[p], dxa[p]);
                dxa[p] = da;
                dya[p] = ta;
                da = ta;
                let tb = _mm512_fmadd_ps(_mm512_sub_ps(db, dyb[p]), cb[p], dxb[p]);
                dxb[p] = db;
                dyb[p] = tb;
                db = tb;
            }
            let o: [f32; 16] =
                unsafe { std::mem::transmute(_mm512_mul_ps(_mm512_add_ps(da, db), half)) };
            b0[i] = [o[0], o[1]];
            b1[i] = [o[2], o[3]];
            b2[i] = [o[4], o[5]];
            b3[i] = [o[6], o[7]];
            b4[i] = [o[8], o[9]];
            b5[i] = [o[10], o[11]];
            b6[i] = [o[12], o[13]];
            b7[i] = [o[14], o[15]];
        }

        let store_st =
            |hbs: &mut [&mut Self; 8], down: bool, p: usize, xy: usize, br: usize, v: __m512| {
                let arr: [f32; 16] = unsafe { std::mem::transmute(v) };
                for lane in 0..16 {
                    let h = &mut hbs[lane / 2];
                    let dst = if down { &mut h.down } else { &mut h.up };
                    dst[p][xy][br * 2 + (lane & 1)] = arr[lane];
                }
            };
        for p in 0..3 {
            store_st(&mut hbs, false, p, 0, 0, uxa[p]);
            store_st(&mut hbs, false, p, 1, 0, uya[p]);
            store_st(&mut hbs, false, p, 0, 1, uxb[p]);
            store_st(&mut hbs, false, p, 1, 1, uyb[p]);
            store_st(&mut hbs, true, p, 0, 0, dxa[p]);
            store_st(&mut hbs, true, p, 1, 0, dya[p]);
            store_st(&mut hbs, true, p, 0, 1, dxb[p]);
            store_st(&mut hbs, true, p, 1, 1, dyb[p]);
        }
        for h in &mut hbs {
            h.flush_states();
        }
    }

    /// 4-voice SoA 2x oversampled `tanh(drive * x)`.
    #[inline]
    pub fn process_tanh_batch_4(hbs: [&mut Self; 4], io: [&mut [[f32; 2]]; 4], drives: [f32; 4]) {
        let vd: [f32; 8] = std::array::from_fn(|lane| drives[lane / 2]);
        process_batch::<4, 8, _>(hbs, io, TanhOp(vd));
    }

    /// 8-voice SoA 2x oversampled `tanh(drive * x)`.
    #[inline]
    pub fn process_tanh_batch_8(hbs: [&mut Self; 8], io: [&mut [[f32; 2]]; 8], drives: [f32; 8]) {
        if tier() == Tier::Avx512 {
            let vd: [f32; 16] = std::array::from_fn(|lane| drives[lane / 2]);
            process_batch::<8, 16, _>(hbs, io, TanhOp(vd));
            return;
        }
        let [h0, h1, h2, h3, h4, h5, h6, h7] = hbs;
        let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
        Self::process_tanh_batch_4(
            [h0, h1, h2, h3],
            [b0, b1, b2, b3],
            [drives[0], drives[1], drives[2], drives[3]],
        );
        Self::process_tanh_batch_4(
            [h4, h5, h6, h7],
            [b4, b5, b6, b7],
            [drives[4], drives[5], drives[6], drives[7]],
        );
    }

    /// 4-voice SoA 2x oversampled identity pass-through (exact halfband phase response).
    #[inline]
    pub fn process_identity_batch_4(hbs: [&mut Self; 4], io: [&mut [[f32; 2]]; 4]) {
        process_batch::<4, 8, _>(hbs, io, IdentityOp);
    }

    /// 8-voice SoA 2x oversampled identity pass-through.
    /// Kept on original 16-lane AVX-512 kernel (generic 16-lane identity exceeds
    /// the +5% speed gate); non-AVX-512 tiers run 2x generic 4-voice SIMD.
    #[inline]
    pub fn process_identity_batch_8(hbs: [&mut Self; 8], io: [&mut [[f32; 2]]; 8]) {
        #[cfg(target_arch = "x86_64")]
        if tier() == Tier::Avx512 {
            // SAFETY: `tier() == Tier::Avx512` verified avx512f/vl/dq/bw at runtime.
            unsafe { Self::process_identity_batch_8_avx512(hbs, io) };
            return;
        }
        let [h0, h1, h2, h3, h4, h5, h6, h7] = hbs;
        let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
        Self::process_identity_batch_4([h0, h1, h2, h3], [b0, b1, b2, b3]);
        Self::process_identity_batch_4([h4, h5, h6, h7], [b4, b5, b6, b7]);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
    fn process_identity_batch_8_avx512(mut hbs: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        use std::arch::x86_64::*;

        let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
        if n == 0 {
            return;
        }
        let ca: [__m512; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                hbs[lane / 2].coefs[p][lane & 1]
            }))
        });
        let cb: [__m512; 3] = std::array::from_fn(|p| unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                hbs[lane / 2].coefs[p][2 + (lane & 1)]
            }))
        });
        let load_st =
            |hbs: &[&mut Self; 8], down: bool, p: usize, xy: usize, br: usize| -> __m512 {
                unsafe {
                    std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                        let h = &hbs[lane / 2];
                        let arr = if down { &h.down } else { &h.up };
                        arr[p][xy][br * 2 + (lane & 1)]
                    }))
                }
            };
        let mut uxa = [
            load_st(&hbs, false, 0, 0, 0),
            load_st(&hbs, false, 1, 0, 0),
            load_st(&hbs, false, 2, 0, 0),
        ];
        let mut uya = [
            load_st(&hbs, false, 0, 1, 0),
            load_st(&hbs, false, 1, 1, 0),
            load_st(&hbs, false, 2, 1, 0),
        ];
        let mut uxb = [
            load_st(&hbs, false, 0, 0, 1),
            load_st(&hbs, false, 1, 0, 1),
            load_st(&hbs, false, 2, 0, 1),
        ];
        let mut uyb = [
            load_st(&hbs, false, 0, 1, 1),
            load_st(&hbs, false, 1, 1, 1),
            load_st(&hbs, false, 2, 1, 1),
        ];
        let mut dxa = [
            load_st(&hbs, true, 0, 0, 0),
            load_st(&hbs, true, 1, 0, 0),
            load_st(&hbs, true, 2, 0, 0),
        ];
        let mut dya = [
            load_st(&hbs, true, 0, 1, 0),
            load_st(&hbs, true, 1, 1, 0),
            load_st(&hbs, true, 2, 1, 0),
        ];
        let mut dxb = [
            load_st(&hbs, true, 0, 0, 1),
            load_st(&hbs, true, 1, 0, 1),
            load_st(&hbs, true, 2, 0, 1),
        ];
        let mut dyb = [
            load_st(&hbs, true, 0, 1, 1),
            load_st(&hbs, true, 1, 1, 1),
            load_st(&hbs, true, 2, 1, 1),
        ];
        let half = _mm512_set1_ps(0.5);

        let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
        for i in 0..n {
            let x: __m512 = unsafe {
                std::mem::transmute([
                    b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
                    b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
                ])
            };
            let mut ua = x;
            let mut ub = x;
            for p in 0..3 {
                let ta = _mm512_fmadd_ps(_mm512_sub_ps(ua, uya[p]), ca[p], uxa[p]);
                uxa[p] = ua;
                uya[p] = ta;
                ua = ta;
                let tb = _mm512_fmadd_ps(_mm512_sub_ps(ub, uyb[p]), cb[p], uxb[p]);
                uxb[p] = ub;
                uyb[p] = tb;
                ub = tb;
            }
            let mut da = ub;
            let mut db = ua;
            for p in 0..3 {
                let ta = _mm512_fmadd_ps(_mm512_sub_ps(da, dya[p]), ca[p], dxa[p]);
                dxa[p] = da;
                dya[p] = ta;
                da = ta;
                let tb = _mm512_fmadd_ps(_mm512_sub_ps(db, dyb[p]), cb[p], dxb[p]);
                dxb[p] = db;
                dyb[p] = tb;
                db = tb;
            }
            let o: [f32; 16] =
                unsafe { std::mem::transmute(_mm512_mul_ps(_mm512_add_ps(da, db), half)) };
            b0[i] = [o[0], o[1]];
            b1[i] = [o[2], o[3]];
            b2[i] = [o[4], o[5]];
            b3[i] = [o[6], o[7]];
            b4[i] = [o[8], o[9]];
            b5[i] = [o[10], o[11]];
            b6[i] = [o[12], o[13]];
            b7[i] = [o[14], o[15]];
        }

        let store_st =
            |hbs: &mut [&mut Self; 8], down: bool, p: usize, xy: usize, br: usize, v: __m512| {
                let arr: [f32; 16] = unsafe { std::mem::transmute(v) };
                for lane in 0..16 {
                    let h = &mut hbs[lane / 2];
                    let dst = if down { &mut h.down } else { &mut h.up };
                    dst[p][xy][br * 2 + (lane & 1)] = arr[lane];
                }
            };
        for p in 0..3 {
            store_st(&mut hbs, false, p, 0, 0, uxa[p]);
            store_st(&mut hbs, false, p, 1, 0, uya[p]);
            store_st(&mut hbs, false, p, 0, 1, uxb[p]);
            store_st(&mut hbs, false, p, 1, 1, uyb[p]);
            store_st(&mut hbs, true, p, 0, 0, dxa[p]);
            store_st(&mut hbs, true, p, 1, 0, dya[p]);
            store_st(&mut hbs, true, p, 0, 1, dxb[p]);
            store_st(&mut hbs, true, p, 1, 1, dyb[p]);
        }
        for h in &mut hbs {
            h.flush_states();
        }
    }

    /// 2x oversampled `tanh(drive * x)` (bit-exact chunk invariant).
    #[inline]
    pub fn process_tanh(&mut self, io: &mut [[f32; 2]], drive: f32) {
        struct Work<'a> {
            hb: &'a mut Halfband,
            io: &'a mut [[f32; 2]],
            drive: f32,
        }
        impl Vectorize for Work<'_> {
            type Output = ();
            #[inline(always)]
            fn run(self) {
                const CHUNK: usize = 32;
                let [c0, c1, c2, ..] = self.hb.coefs;
                let [
                    [mut ux0, mut uy0],
                    [mut ux1, mut uy1],
                    [mut ux2, mut uy2],
                    ..,
                ] = self.hb.up;
                let [
                    [mut dx0, mut dy0],
                    [mut dx1, mut dy1],
                    [mut dx2, mut dy2],
                    ..,
                ] = self.hb.down;
                let drive = self.drive;

                if self.io.len() <= 4 {
                    let mut buf = [[0.0f32; 4]; 4];
                    let n = self.io.len();
                    for (frame, slot) in self.io.iter().zip(buf.iter_mut()) {
                        let [l, r] = *frame;
                        let t0 = step_lanes_4([l, r, l, r], c0, &mut ux0, &mut uy0);
                        let t1 = step_lanes_4(t0, c1, &mut ux1, &mut uy1);
                        *slot = step_lanes_4(t1, c2, &mut ux2, &mut uy2);
                    }
                    if let Some(s) = buf.get_mut(..n) {
                        for v in s.as_flattened_mut().iter_mut() {
                            *v = fast_tanh_elem((*v).algebraic_mul(drive));
                        }
                        for (frame, &st) in self.io.iter_mut().zip(s.iter()) {
                            let t0 =
                                step_lanes_4([st[2], st[3], st[0], st[1]], c0, &mut dx0, &mut dy0);
                            let t1 = step_lanes_4(t0, c1, &mut dx1, &mut dy1);
                            let o0 = step_lanes_4(t1, c2, &mut dx2, &mut dy2);
                            *frame = [
                                0.5f32.algebraic_mul(o0[0].algebraic_add(o0[2])),
                                0.5f32.algebraic_mul(o0[1].algebraic_add(o0[3])),
                            ];
                        }
                    }
                } else {
                    let mut buf = [[0.0f32; 4]; CHUNK];
                    for chunk in self.io.chunks_mut(CHUNK) {
                        let m = chunk.len();
                        let Some(s) = buf.get_mut(..m) else {
                            continue;
                        };
                        // Pass 1: Upsample
                        for (frame, slot) in chunk.iter().zip(s.iter_mut()) {
                            let [l, r] = *frame;
                            let t0 = step_lanes_4([l, r, l, r], c0, &mut ux0, &mut uy0);
                            let t1 = step_lanes_4(t0, c1, &mut ux1, &mut uy1);
                            *slot = step_lanes_4(t1, c2, &mut ux2, &mut uy2);
                        }
                        // Pass 2: Contiguous loop-vectorized tanh
                        for v in s.as_flattened_mut().iter_mut() {
                            *v = fast_tanh_elem((*v).algebraic_mul(drive));
                        }
                        // Pass 3: Downsample
                        for (frame, &st) in chunk.iter_mut().zip(s.iter()) {
                            let t0 =
                                step_lanes_4([st[2], st[3], st[0], st[1]], c0, &mut dx0, &mut dy0);
                            let t1 = step_lanes_4(t0, c1, &mut dx1, &mut dy1);
                            let o0 = step_lanes_4(t1, c2, &mut dx2, &mut dy2);
                            *frame = [
                                0.5f32.algebraic_mul(o0[0].algebraic_add(o0[2])),
                                0.5f32.algebraic_mul(o0[1].algebraic_add(o0[3])),
                            ];
                        }
                    }
                }

                self.hb.up[0] = [ux0, uy0];
                self.hb.up[1] = [ux1, uy1];
                self.hb.up[2] = [ux2, uy2];
                self.hb.down[0] = [dx0, dy0];
                self.hb.down[1] = [dx1, dy1];
                self.hb.down[2] = [dx2, dy2];
                self.hb.flush_states();
            }
        }
        vectorize(Work {
            hb: self,
            io,
            drive,
        });
    }

    /// 2x oversampled soft clip (`amount >= 1`: `copysign(m*(2-m), x)` with
    /// `m = min(|amount*x|, 1)`; `amount < 1`: dry/wet blend).
    #[inline]
    pub fn process_clip(&mut self, io: &mut [[f32; 2]], amount: f32) {
        struct Work<'a> {
            hb: &'a mut Halfband,
            io: &'a mut [[f32; 2]],
            amount: f32,
        }
        impl Vectorize for Work<'_> {
            type Output = ();
            #[inline(always)]
            fn run(self) {
                #[inline(always)]
                fn run_mode<const HARD: bool>(hb: &mut Halfband, io: &mut [[f32; 2]], amount: f32) {
                    let [c0, c1, c2, ..] = hb.coefs;
                    let [
                        [mut ux0, mut uy0],
                        [mut ux1, mut uy1],
                        [mut ux2, mut uy2],
                        ..,
                    ] = hb.up;
                    let [
                        [mut dx0, mut dy0],
                        [mut dx1, mut dy1],
                        [mut dx2, mut dy2],
                        ..,
                    ] = hb.down;
                    let amt4 = [amount; 4];
                    let dry4 = [1.0 - amount; 4];

                    for frame in io.iter_mut() {
                        let [l, r] = *frame;
                        let t0 = step_lanes_4([l, r, l, r], c0, &mut ux0, &mut uy0);
                        let t1 = step_lanes_4(t0, c1, &mut ux1, &mut uy1);
                        let u0 = step_lanes_4(t1, c2, &mut ux2, &mut uy2);

                        let s0 = if HARD {
                            clip_hard_lanes(u0, amt4)
                        } else {
                            clip_soft_lanes(u0, amt4, dry4)
                        };

                        let t0 = step_lanes_4([s0[2], s0[3], s0[0], s0[1]], c0, &mut dx0, &mut dy0);
                        let t1 = step_lanes_4(t0, c1, &mut dx1, &mut dy1);
                        let o0 = step_lanes_4(t1, c2, &mut dx2, &mut dy2);

                        *frame = [
                            0.5f32.algebraic_mul(o0[0].algebraic_add(o0[2])),
                            0.5f32.algebraic_mul(o0[1].algebraic_add(o0[3])),
                        ];
                    }

                    hb.up[0] = [ux0, uy0];
                    hb.up[1] = [ux1, uy1];
                    hb.up[2] = [ux2, uy2];
                    hb.down[0] = [dx0, dy0];
                    hb.down[1] = [dx1, dy1];
                    hb.down[2] = [dx2, dy2];
                    hb.flush_states();
                }
                if self.amount >= 1.0 {
                    run_mode::<true>(self.hb, self.io, self.amount);
                } else {
                    run_mode::<false>(self.hb, self.io, self.amount);
                }
            }
        }
        vectorize(Work {
            hb: self,
            io,
            amount,
        });
    }

    /// 2x oversampled ColorSat character 0 (`tanh(u / 0.47) * 0.47`) with
    /// optional bass-saver sub-crossover and DC blocker.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn process_colorsat_char0(
        &mut self,
        io: &mut [[f32; 2]],
        gain: f32,
        saver: f32,
        sub_c: f32,
        sub_lp: &mut [f32; 2],
        dc_st: &mut [[f32; 2]; 2],
        dc_r: f32,
    ) {
        struct Work<'a> {
            hb: &'a mut Halfband,
            io: &'a mut [[f32; 2]],
            gain: f32,
            saver: f32,
            sub_c: f32,
            sub_lp: &'a mut [f32; 2],
            dc_st: &'a mut [[f32; 2]; 2],
            dc_r: f32,
        }
        impl Vectorize for Work<'_> {
            type Output = ();
            #[inline(always)]
            fn run(self) {
                #[inline(always)]
                #[allow(clippy::too_many_arguments)]
                fn run_mode<const HAS_SAVER: bool>(
                    hb: &mut Halfband,
                    io: &mut [[f32; 2]],
                    gain: f32,
                    saver: f32,
                    sub_c: f32,
                    sub_lp: &mut [f32; 2],
                    dc_st: &mut [[f32; 2]; 2],
                    dc_r: f32,
                ) {
                    const CHUNK: usize = 32;
                    let [c0, c1, c2, ..] = hb.coefs;
                    let [
                        [mut ux0, mut uy0],
                        [mut ux1, mut uy1],
                        [mut ux2, mut uy2],
                        ..,
                    ] = hb.up;
                    let [
                        [mut dx0, mut dy0],
                        [mut dx1, mut dy1],
                        [mut dx2, mut dy2],
                        ..,
                    ] = hb.down;
                    let scale = gain * (1.0 / 0.47);
                    let mut slp = *sub_lp;
                    let mut dcx = [dc_st[0][0], dc_st[1][0]];
                    let mut dcy = [dc_st[0][1], dc_st[1][1]];

                    #[inline(always)]
                    fn sub_step(
                        u: [f32; 4],
                        slp: &mut [f32; 2],
                        sub_c: f32,
                        saver: f32,
                    ) -> ([f32; 4], [f32; 4]) {
                        let sa0 =
                            slp[0].algebraic_add(u[0].algebraic_sub(slp[0]).algebraic_mul(sub_c));
                        let sa1 =
                            slp[1].algebraic_add(u[1].algebraic_sub(slp[1]).algebraic_mul(sub_c));
                        let sb0 = sa0.algebraic_add(u[2].algebraic_sub(sa0).algebraic_mul(sub_c));
                        let sb1 = sa1.algebraic_add(u[3].algebraic_sub(sa1).algebraic_mul(sub_c));
                        *slp = [sb0, sb1];
                        let sv = [
                            sa0.algebraic_mul(saver),
                            sa1.algebraic_mul(saver),
                            sb0.algebraic_mul(saver),
                            sb1.algebraic_mul(saver),
                        ];
                        let inp = [
                            u[0].algebraic_sub(sv[0]),
                            u[1].algebraic_sub(sv[1]),
                            u[2].algebraic_sub(sv[2]),
                            u[3].algebraic_sub(sv[3]),
                        ];
                        (inp, sv)
                    }

                    #[inline(always)]
                    fn dc_step(
                        c: [f32; 4],
                        dcx: &mut [f32; 2],
                        dcy: &mut [f32; 2],
                        dc_r: f32,
                    ) -> [f32; 4] {
                        let y0a = c[0]
                            .algebraic_sub(dcx[0])
                            .algebraic_add(dc_r.algebraic_mul(dcy[0]));
                        let y1a = c[1]
                            .algebraic_sub(dcx[1])
                            .algebraic_add(dc_r.algebraic_mul(dcy[1]));
                        let y0b = c[2]
                            .algebraic_sub(c[0])
                            .algebraic_add(dc_r.algebraic_mul(y0a));
                        let y1b = c[3]
                            .algebraic_sub(c[1])
                            .algebraic_add(dc_r.algebraic_mul(y1a));
                        *dcx = [c[2], c[3]];
                        *dcy = [y0b, y1b];
                        [y0a, y1a, y0b, y1b]
                    }

                    if io.len() <= 4 {
                        let n = io.len();
                        let mut in_buf = [[0.0f32; 4]; 4];
                        let mut sv_buf = [[0.0f32; 4]; 4];
                        if let (Some(in_s), Some(sv_s)) = (in_buf.get_mut(..n), sv_buf.get_mut(..n))
                        {
                            for ((frame, inp_o), sv_o) in
                                io.iter().zip(in_s.iter_mut()).zip(sv_s.iter_mut())
                            {
                                let [l, r] = *frame;
                                let t0 = step_lanes_4([l, r, l, r], c0, &mut ux0, &mut uy0);
                                let t1 = step_lanes_4(t0, c1, &mut ux1, &mut uy1);
                                let u0 = step_lanes_4(t1, c2, &mut ux2, &mut uy2);
                                if HAS_SAVER {
                                    let (i0, s0) = sub_step(u0, &mut slp, sub_c, saver);
                                    *inp_o = i0;
                                    *sv_o = s0;
                                } else {
                                    *inp_o = u0;
                                }
                            }
                            for v in in_s.as_flattened_mut().iter_mut() {
                                *v = fast_tanh_elem((*v).algebraic_mul(scale)).algebraic_mul(0.47);
                            }
                            for ((frame, &cf0), &sv0) in
                                io.iter_mut().zip(in_s.iter()).zip(sv_s.iter())
                            {
                                let mut s0 = dc_step(cf0, &mut dcx, &mut dcy, dc_r);
                                if HAS_SAVER {
                                    for k in 0..4 {
                                        s0[k] = s0[k].algebraic_add(sv0[k]);
                                    }
                                }
                                let t0 = step_lanes_4(
                                    [s0[2], s0[3], s0[0], s0[1]],
                                    c0,
                                    &mut dx0,
                                    &mut dy0,
                                );
                                let t1 = step_lanes_4(t0, c1, &mut dx1, &mut dy1);
                                let o0 = step_lanes_4(t1, c2, &mut dx2, &mut dy2);
                                *frame = [
                                    0.5f32.algebraic_mul(o0[0].algebraic_add(o0[2])),
                                    0.5f32.algebraic_mul(o0[1].algebraic_add(o0[3])),
                                ];
                            }
                        }
                    } else {
                        let mut in_buf = [[0.0f32; 4]; CHUNK];
                        let mut sv_buf = [[0.0f32; 4]; CHUNK];
                        for chunk in io.chunks_mut(CHUNK) {
                            let m = chunk.len();
                            let (Some(in_s), Some(sv_s)) =
                                (in_buf.get_mut(..m), sv_buf.get_mut(..m))
                            else {
                                continue;
                            };
                            // Pass 1: Upsample + optional bass-saver LP
                            for ((frame, inp_o), sv_o) in
                                chunk.iter().zip(in_s.iter_mut()).zip(sv_s.iter_mut())
                            {
                                let [l, r] = *frame;
                                let t0 = step_lanes_4([l, r, l, r], c0, &mut ux0, &mut uy0);
                                let t1 = step_lanes_4(t0, c1, &mut ux1, &mut uy1);
                                let u0 = step_lanes_4(t1, c2, &mut ux2, &mut uy2);
                                if HAS_SAVER {
                                    let (i0, s0) = sub_step(u0, &mut slp, sub_c, saver);
                                    *inp_o = i0;
                                    *sv_o = s0;
                                } else {
                                    *inp_o = u0;
                                }
                            }
                            // Pass 2: Contiguous loop-vectorized tanh * 0.47
                            for v in in_s.as_flattened_mut().iter_mut() {
                                *v = fast_tanh_elem((*v).algebraic_mul(scale)).algebraic_mul(0.47);
                            }
                            // Pass 3: DC blocker + optional bass-saver recombine + Downsample
                            for ((frame, &cf0), &sv0) in
                                chunk.iter_mut().zip(in_s.iter()).zip(sv_s.iter())
                            {
                                let mut s0 = dc_step(cf0, &mut dcx, &mut dcy, dc_r);
                                if HAS_SAVER {
                                    for k in 0..4 {
                                        s0[k] = s0[k].algebraic_add(sv0[k]);
                                    }
                                }
                                let t0 = step_lanes_4(
                                    [s0[2], s0[3], s0[0], s0[1]],
                                    c0,
                                    &mut dx0,
                                    &mut dy0,
                                );
                                let t1 = step_lanes_4(t0, c1, &mut dx1, &mut dy1);
                                let o0 = step_lanes_4(t1, c2, &mut dx2, &mut dy2);
                                *frame = [
                                    0.5f32.algebraic_mul(o0[0].algebraic_add(o0[2])),
                                    0.5f32.algebraic_mul(o0[1].algebraic_add(o0[3])),
                                ];
                            }
                        }
                    }

                    *sub_lp = [flush_f32(slp[0]), flush_f32(slp[1])];
                    *dc_st = [[dcx[0], flush_f32(dcy[0])], [dcx[1], flush_f32(dcy[1])]];
                    hb.up[0] = [ux0, uy0];
                    hb.up[1] = [ux1, uy1];
                    hb.up[2] = [ux2, uy2];
                    hb.down[0] = [dx0, dy0];
                    hb.down[1] = [dx1, dy1];
                    hb.down[2] = [dx2, dy2];
                    hb.flush_states();
                }
                if self.saver != 0.0 {
                    run_mode::<true>(
                        self.hb,
                        self.io,
                        self.gain,
                        self.saver,
                        self.sub_c,
                        self.sub_lp,
                        self.dc_st,
                        self.dc_r,
                    );
                } else {
                    run_mode::<false>(
                        self.hb,
                        self.io,
                        self.gain,
                        self.saver,
                        self.sub_c,
                        self.sub_lp,
                        self.dc_st,
                        self.dc_r,
                    );
                }
            }
        }
        vectorize(Work {
            hb: self,
            io,
            gain,
            saver,
            sub_c,
            sub_lp,
            dc_st,
            dc_r,
        });
    }
}

// ============================================================================
// Overdrive SIMD Kernels (kept on original AVX2/AVX-512 intrinsics: table
// gather + cross-lane shuffles exceed the +5% speed gate in generic Rust)
// ============================================================================

const OD_UP1: [f32; 4] = [-0.070_312_5, 0.867_187_5, 0.226_562_5, -0.023_437_5];
const OD_UP2: [f32; 4] = [-0.0625, 0.5625, 0.5625, -0.0625];
const OD_UP3: [f32; 4] = [-0.023_437_5, 0.226_562_5, 0.867_187_5, -0.070_312_5];
const OD_C0: [f32; 4] = [-3.0 / 512.0, -8.0 / 512.0, -9.0 / 512.0, 0.0];
const OD_C1: [f32; 4] = [29.0 / 512.0, 72.0 / 512.0, 111.0 / 512.0, 128.0 / 512.0];
const OD_C2: [f32; 4] = [111.0 / 512.0, 72.0 / 512.0, 29.0 / 512.0, 0.0];
const OD_C3: [f32; 4] = [-9.0 / 512.0, -8.0 / 512.0, -3.0 / 512.0, 0.0];

#[inline(always)]
fn od_lookup_scalar(table: &[f32; 256], m: f32) -> f32 {
    let m = if m.is_nan() {
        128.0
    } else {
        m.clamp(0.0, 255.0)
    };
    let i = m as usize;
    let a = table[i.min(255)];
    let b = table[(i + 1).min(255)];
    a.algebraic_add((b.algebraic_sub(a)).algebraic_mul(m - i as f32))
}

#[inline(always)]
fn od_cubic_scalar([a0, a1, a2, a3]: [f32; 4], u: [f32; 4]) -> f32 {
    a1.algebraic_mul(u[1])
        .algebraic_add(a3.algebraic_mul(u[3]))
        .algebraic_add(a0.algebraic_mul(u[0]).algebraic_add(a2.algebraic_mul(u[2])))
        .algebraic_add(128.0)
}

#[inline(always)]
fn od_sample_scalar(
    l: &mut [[f32; 4]; 8],
    x: f32,
    g: [f32; 4],
    split: [f32; 4],
    smooth: [f32; 4],
    table: &[f32; 256],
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
        od_lookup_scalar(table, a1.algebraic_add(128.0)),
        od_lookup_scalar(table, od_cubic_scalar(av, OD_UP1)),
        od_lookup_scalar(table, od_cubic_scalar(av, OD_UP2)),
        od_lookup_scalar(table, od_cubic_scalar(av, OD_UP3)),
    ];
    let acc0 = y[0]
        .algebraic_mul(OD_C0[0])
        .algebraic_add(h0[0].algebraic_mul(OD_C1[0]))
        .algebraic_add(h1[0].algebraic_mul(OD_C2[0]))
        .algebraic_add(h2[0].algebraic_mul(OD_C3[0]));
    let acc1 = y[1]
        .algebraic_mul(OD_C0[1])
        .algebraic_add(h0[1].algebraic_mul(OD_C1[1]))
        .algebraic_add(h1[1].algebraic_mul(OD_C2[1]))
        .algebraic_add(h2[1].algebraic_mul(OD_C3[1]));
    let acc2 = y[2]
        .algebraic_mul(OD_C0[2])
        .algebraic_add(h0[2].algebraic_mul(OD_C1[2]))
        .algebraic_add(h1[2].algebraic_mul(OD_C2[2]))
        .algebraic_add(h2[2].algebraic_mul(OD_C3[2]));
    let acc3 = h0[3].algebraic_mul(OD_C1[3]);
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

/// Processes a single stereo overdrive chunk (`<= 32` frames) with 2-channel ×
/// 4-phase AVX2+FMA vectorization.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn overdrive_stereo_chunk(
    ch: &mut [[[f32; 4]; 8]; 2],
    io: &mut [[f32; 2]],
    gain: &mut [f32; 4],
    step: [f32; 4],
    settled: bool,
    split: [f32; 4],
    smooth: [f32; 4],
    table: &[f32; 256],
) {
    #[cfg(target_arch = "x86_64")]
    if tier() >= Tier::Avx2 {
        // SAFETY: `tier() >= Tier::Avx2` verified avx2 + fma at runtime.
        unsafe {
            overdrive_stereo_chunk_avx2(ch, io, gain, step, settled, split, smooth, table);
        }
        return;
    }
    struct Work<'a> {
        ch: &'a mut [[[f32; 4]; 8]; 2],
        io: &'a mut [[f32; 2]],
        gain: &'a mut [f32; 4],
        step: [f32; 4],
        settled: bool,
        split: [f32; 4],
        smooth: [f32; 4],
        table: &'a [f32; 256],
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let mut g = *self.gain;
            for frame in self.io {
                if !self.settled {
                    for k in 0..4 {
                        g[k] = g[k].algebraic_add(self.step[k]);
                    }
                }
                frame[0] = od_sample_scalar(
                    &mut self.ch[0],
                    frame[0],
                    g,
                    self.split,
                    self.smooth,
                    self.table,
                );
                frame[1] = od_sample_scalar(
                    &mut self.ch[1],
                    frame[1],
                    g,
                    self.split,
                    self.smooth,
                    self.table,
                );
            }
            *self.gain = g;
        }
    }
    vectorize(Work {
        ch,
        io,
        gain,
        step,
        settled,
        split,
        smooth,
        table,
    });
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
fn overdrive_stereo_chunk_avx2(
    ch: &mut [[[f32; 4]; 8]; 2],
    io: &mut [[f32; 2]],
    gain: &mut [f32; 4],
    step: [f32; 4],
    settled: bool,
    split: [f32; 4],
    smooth: [f32; 4],
    table: &[f32; 256],
) {
    use std::arch::x86_64::*;

    let pairs: [[f32; 2]; 256] = std::array::from_fn(|i| {
        if i < 255 {
            [table[i], table[i + 1] - table[i]]
        } else {
            [table[255], 0.0]
        }
    });

    let vsplit: __m256 = unsafe {
        std::mem::transmute([
            split[0], split[1], split[2], split[3], split[0], split[1], split[2], split[3],
        ])
    };
    let vsmooth: __m256 = unsafe {
        std::mem::transmute([
            smooth[0], smooth[1], smooth[2], smooth[3], smooth[0], smooth[1], smooth[2], smooth[3],
        ])
    };
    let mut vgain: __m256 = unsafe {
        std::mem::transmute([
            gain[0], gain[1], gain[2], gain[3], gain[0], gain[1], gain[2], gain[3],
        ])
    };
    let vstep: __m256 = unsafe {
        std::mem::transmute([
            step[0], step[1], step[2], step[3], step[0], step[1], step[2], step[3],
        ])
    };

    let u_a0 = _mm256_setr_ps(
        0.0, OD_UP1[0], OD_UP2[0], OD_UP3[0], 0.0, OD_UP1[0], OD_UP2[0], OD_UP3[0],
    );
    let u_a1 = _mm256_setr_ps(
        1.0, OD_UP1[1], OD_UP2[1], OD_UP3[1], 1.0, OD_UP1[1], OD_UP2[1], OD_UP3[1],
    );
    let u_a2 = _mm256_setr_ps(
        0.0, OD_UP1[2], OD_UP2[2], OD_UP3[2], 0.0, OD_UP1[2], OD_UP2[2], OD_UP3[2],
    );
    let u_a3 = _mm256_setr_ps(
        0.0, OD_UP1[3], OD_UP2[3], OD_UP3[3], 0.0, OD_UP1[3], OD_UP2[3], OD_UP3[3],
    );
    let c0 = _mm256_setr_ps(
        OD_C0[0], OD_C0[1], OD_C0[2], OD_C0[3], OD_C0[0], OD_C0[1], OD_C0[2], OD_C0[3],
    );
    let c1 = _mm256_setr_ps(
        OD_C1[0], OD_C1[1], OD_C1[2], OD_C1[3], OD_C1[0], OD_C1[1], OD_C1[2], OD_C1[3],
    );
    let c2 = _mm256_setr_ps(
        OD_C2[0], OD_C2[1], OD_C2[2], OD_C2[3], OD_C2[0], OD_C2[1], OD_C2[2], OD_C2[3],
    );
    let c3 = _mm256_setr_ps(
        OD_C3[0], OD_C3[1], OD_C3[2], OD_C3[3], OD_C3[0], OD_C3[1], OD_C3[2], OD_C3[3],
    );
    let zero = _mm256_setzero_ps();
    let v128 = _mm256_set1_ps(128.0);
    let v255 = _mm256_set1_ps(255.0);

    let load_pair = |ch: &[[[f32; 4]; 8]; 2], idx: usize| -> __m256 {
        unsafe { std::mem::transmute([ch[0][idx], ch[1][idx]]) }
    };
    let mut vp = load_pair(ch, 0);
    let mut vs = load_pair(ch, 1);
    let mut q_l = ch[0][2];
    let mut q_r = ch[1][2];
    let mut a_l = ch[0][3];
    let mut a_r = ch[1][3];
    let mut ve = load_pair(ch, 4);
    let mut vh0 = load_pair(ch, 5);
    let mut vh1 = load_pair(ch, 6);
    let mut vh2 = load_pair(ch, 7);

    for frame in io.iter_mut() {
        if !settled {
            vgain = _mm256_add_ps(vgain, vstep);
        }
        let mut p_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(vp) };
        p_arr[0][1] = frame[0];
        p_arr[1][1] = frame[1];
        vp = unsafe { std::mem::transmute(p_arr) };

        let vd = _mm256_sub_ps(vp, vs);
        vs = _mm256_fmadd_ps(vd, vsplit, vs);
        let vv = _mm256_mul_ps(vd, vgain);
        let d_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(vd) };
        let v_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(vv) };

        let qn1_l = q_l[0];
        let qn1_r = q_r[0];
        q_l = [q_l[2], qn1_l, q_l[3], v_arr[0][1]];
        q_r = [q_r[2], qn1_r, q_r[3], v_arr[1][1]];
        a_l[0] = v_arr[0][0];
        a_r[0] = v_arr[1][0];

        let va0 = _mm256_setr_ps(
            a_l[0], a_l[0], a_l[0], a_l[0], a_r[0], a_r[0], a_r[0], a_r[0],
        );
        let va1 = _mm256_setr_ps(
            a_l[1], a_l[1], a_l[1], a_l[1], a_r[1], a_r[1], a_r[1], a_r[1],
        );
        let va2 = _mm256_setr_ps(
            a_l[2], a_l[2], a_l[2], a_l[2], a_r[2], a_r[2], a_r[2], a_r[2],
        );
        let va3 = _mm256_setr_ps(
            a_l[3], a_l[3], a_l[3], a_l[3], a_r[3], a_r[3], a_r[3], a_r[3],
        );

        let m = _mm256_add_ps(
            _mm256_fmadd_ps(va1, u_a1, _mm256_mul_ps(va3, u_a3)),
            _mm256_fmadd_ps(va0, u_a0, _mm256_fmadd_ps(va2, u_a2, v128)),
        );
        let nan_mask = _mm256_cmp_ps::<_CMP_UNORD_Q>(m, m);
        let mc = _mm256_blendv_ps(_mm256_max_ps(zero, _mm256_min_ps(m, v255)), v128, nan_mask);
        let idx = _mm256_cvttps_epi32(mc);
        let frac = _mm256_sub_ps(mc, _mm256_cvtepi32_ps(idx));
        let idxs: [u32; 8] = unsafe { std::mem::transmute(idx) };
        let mut la_arr = [0.0f32; 8];
        let mut ld_arr = [0.0f32; 8];
        for k in 0..8 {
            let [a, d] = pairs[(idxs[k] as usize) & 255];
            la_arr[k] = a;
            ld_arr[k] = d;
        }
        let la: __m256 = unsafe { std::mem::transmute(la_arr) };
        let ld: __m256 = unsafe { std::mem::transmute(ld_arr) };
        let vy = _mm256_fmadd_ps(ld, frac, la);

        let vacc = _mm256_fmadd_ps(
            vy,
            c0,
            _mm256_fmadd_ps(vh0, c1, _mm256_fmadd_ps(vh1, c2, _mm256_mul_ps(vh2, c3))),
        );
        vh2 = vh1;
        vh1 = vh0;
        vh0 = vy;

        let acc_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(vacc) };
        let f_l = (acc_arr[0][1] + acc_arr[0][3]) + (acc_arr[0][0] + acc_arr[0][2]);
        let f_r = (acc_arr[1][1] + acc_arr[1][3]) + (acc_arr[1][0] + acc_arr[1][2]);

        a_l = [a_l[0], a_l[0], a_l[1], a_l[2]];
        a_r = [a_r[0], a_r[0], a_r[1], a_r[2]];

        let target_e: __m256 = unsafe {
            std::mem::transmute([
                v_arr[0][0] * v_arr[0][0],
                f_l,
                v_arr[0][2],
                0.0,
                v_arr[1][0] * v_arr[1][0],
                f_r,
                v_arr[1][2],
                0.0,
            ])
        };
        ve = _mm256_fmadd_ps(_mm256_sub_ps(target_e, ve), vsmooth, ve);
        let e_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(ve) };
        let fed_l = qn1_l + e_arr[0][1];
        let fed_r = qn1_r + e_arr[1][1];
        vp = unsafe {
            std::mem::transmute([
                d_arr[0][1],
                d_arr[0][1],
                fed_l,
                fed_l,
                d_arr[1][1],
                d_arr[1][1],
                fed_r,
                fed_r,
            ])
        };
        *frame = [e_arr[0][2], e_arr[1][2]];
    }

    let store_pair = |ch: &mut [[[f32; 4]; 8]; 2], idx: usize, v: __m256| {
        let arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(v) };
        ch[0][idx] = arr[0];
        ch[1][idx] = arr[1];
    };
    store_pair(ch, 0, vp);
    store_pair(ch, 1, vs);
    ch[0][2] = q_l;
    ch[1][2] = q_r;
    ch[0][3] = a_l;
    ch[1][3] = a_r;
    store_pair(ch, 4, ve);
    store_pair(ch, 5, vh0);
    store_pair(ch, 6, vh1);
    store_pair(ch, 7, vh2);
    if !settled {
        let g_arr: [[f32; 4]; 2] = unsafe { std::mem::transmute(vgain) };
        *gain = g_arr[0];
    }
}

/// Processes 4 stereo settled `Overdrive` voices (sharing `table`) in lockstep
/// using 8-lane AVX2+FMA SoA vectorization.
#[inline]
pub fn overdrive_4voice_chunk(
    states: [&mut [[[f32; 4]; 8]; 2]; 4],
    io: [&mut [[f32; 2]]; 4],
    gains: [[f32; 4]; 4],
    splits: [[f32; 4]; 4],
    smooths: [[f32; 4]; 4],
    table: &[f32; 256],
) {
    #[cfg(target_arch = "x86_64")]
    if tier() >= Tier::Avx2 {
        // SAFETY: `tier() >= Tier::Avx2` verified avx2 + fma at runtime.
        unsafe { overdrive_4voice_chunk_avx2(states, io, gains, splits, smooths, table) };
        return;
    }
    overdrive_4voice_chunk_vec(states, io, gains, splits, smooths, table);
}

fn overdrive_4voice_chunk_vec(
    states: [&mut [[[f32; 4]; 8]; 2]; 4],
    io: [&mut [[f32; 2]]; 4],
    gains: [[f32; 4]; 4],
    splits: [[f32; 4]; 4],
    smooths: [[f32; 4]; 4],
    table: &[f32; 256],
) {
    struct Work<'a> {
        states: [&'a mut [[[f32; 4]; 8]; 2]; 4],
        io: [&'a mut [[f32; 2]]; 4],
        gains: [[f32; 4]; 4],
        splits: [[f32; 4]; 4],
        smooths: [[f32; 4]; 4],
        table: &'a [f32; 256],
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            let n = self.io.iter().map(|b| b.len()).min().unwrap_or(0);
            if n == 0 {
                return;
            }
            for i in 0..n {
                for v in 0..4 {
                    let g = self.gains[v];
                    let sp = self.splits[v];
                    let sm = self.smooths[v];
                    let [xl, xr] = self.io[v][i];
                    let ol = od_sample_scalar(&mut self.states[v][0], xl, g, sp, sm, self.table);
                    let or = od_sample_scalar(&mut self.states[v][1], xr, g, sp, sm, self.table);
                    self.io[v][i] = [ol, or];
                }
            }
        }
    }
    vectorize(Work {
        states,
        io,
        gains,
        splits,
        smooths,
        table,
    });
}

/// Processes 8 stereo settled `Overdrive` voices (sharing `table`) in lockstep
/// using 16-lane AVX-512 ZMM registers when available, else 2x 4-voice AVX2.
#[inline]
pub fn overdrive_8voice_chunk(
    states: [&mut [[[f32; 4]; 8]; 2]; 8],
    io: [&mut [[f32; 2]]; 8],
    gains: [[f32; 4]; 8],
    splits: [[f32; 4]; 8],
    smooths: [[f32; 4]; 8],
    table: &[f32; 256],
) {
    #[cfg(target_arch = "x86_64")]
    if tier() == Tier::Avx512 {
        // SAFETY: `tier() == Tier::Avx512` verified avx512f/vl/dq/bw at runtime.
        unsafe { overdrive_8voice_chunk_avx512(states, io, gains, splits, smooths, table) };
        return;
    }
    let [s0, s1, s2, s3, s4, s5, s6, s7] = states;
    let [b0, b1, b2, b3, b4, b5, b6, b7] = io;
    overdrive_4voice_chunk(
        [s0, s1, s2, s3],
        [b0, b1, b2, b3],
        [gains[0], gains[1], gains[2], gains[3]],
        [splits[0], splits[1], splits[2], splits[3]],
        [smooths[0], smooths[1], smooths[2], smooths[3]],
        table,
    );
    overdrive_4voice_chunk(
        [s4, s5, s6, s7],
        [b4, b5, b6, b7],
        [gains[4], gains[5], gains[6], gains[7]],
        [splits[4], splits[5], splits[6], splits[7]],
        [smooths[4], smooths[5], smooths[6], smooths[7]],
        table,
    );
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn overdrive_4voice_chunk_avx2(
    mut states: [&mut [[[f32; 4]; 8]; 2]; 4],
    mut io: [&mut [[f32; 2]]; 4],
    gains: [[f32; 4]; 4],
    splits: [[f32; 4]; 4],
    smooths: [[f32; 4]; 4],
    table: &[f32; 256],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 {
        return;
    }
    let pairs: [[f32; 2]; 256] = std::array::from_fn(|i| {
        if i < 255 {
            [table[i], table[i + 1] - table[i]]
        } else {
            [table[255], 0.0]
        }
    });

    let load_p = |arr: &[[f32; 4]; 4], k: usize| -> __m256 {
        unsafe { std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| arr[lane / 2][k])) }
    };
    let load_s = |st: &[&mut [[[f32; 4]; 8]; 2]; 4], blk: usize, k: usize| -> __m256 {
        unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 8, _>(|lane| {
                st[lane / 2][lane & 1][blk][k]
            }))
        }
    };

    let (sp0, sp1, sp2) = (load_p(&splits, 0), load_p(&splits, 1), load_p(&splits, 2));
    let (sm0, sm1, sm2) = (
        load_p(&smooths, 0),
        load_p(&smooths, 1),
        load_p(&smooths, 2),
    );
    let (g0, g1, g2) = (load_p(&gains, 0), load_p(&gains, 1), load_p(&gains, 2));

    let mut p0 = load_s(&states, 0, 0);
    let mut p2 = load_s(&states, 0, 2);
    let mut s0 = load_s(&states, 1, 0);
    let mut s1 = load_s(&states, 1, 1);
    let mut s2 = load_s(&states, 1, 2);
    let mut q0 = load_s(&states, 2, 0);
    let mut q1 = load_s(&states, 2, 1);
    let mut q2 = load_s(&states, 2, 2);
    let mut q3 = load_s(&states, 2, 3);
    let mut a0 = load_s(&states, 3, 0);
    let mut a1 = load_s(&states, 3, 1);
    let mut a2 = load_s(&states, 3, 2);
    let mut a3 = load_s(&states, 3, 3);
    let mut e0 = load_s(&states, 4, 0);
    let mut e1 = load_s(&states, 4, 1);
    let mut e2 = load_s(&states, 4, 2);
    let mut h0: [__m256; 4] = std::array::from_fn(|k| load_s(&states, 5, k));
    let mut h1: [__m256; 4] = std::array::from_fn(|k| load_s(&states, 6, k));
    let mut h2: [__m256; 4] = std::array::from_fn(|k| load_s(&states, 7, k));

    let zero = _mm256_setzero_ps();
    let v128 = _mm256_set1_ps(128.0);
    let v255 = _mm256_set1_ps(255.0);

    macro_rules! look8 {
        ($m:expr) => {{
            let nan_mask = _mm256_cmp_ps::<_CMP_UNORD_Q>($m, $m);
            let mc = _mm256_blendv_ps(_mm256_max_ps(zero, _mm256_min_ps($m, v255)), v128, nan_mask);
            let idx = _mm256_cvttps_epi32(mc);
            let frac = _mm256_sub_ps(mc, _mm256_cvtepi32_ps(idx));
            let idxs: [u32; 8] = unsafe { std::mem::transmute(idx) };
            let mut a_arr = [0.0f32; 8];
            let mut d_arr = [0.0f32; 8];
            for k in 0..8 {
                let [a, d] = pairs[(idxs[k] as usize) & 255];
                a_arr[k] = a;
                d_arr[k] = d;
            }
            let la: __m256 = unsafe { std::mem::transmute(a_arr) };
            let ld: __m256 = unsafe { std::mem::transmute(d_arr) };
            _mm256_fmadd_ps(ld, frac, la)
        }};
    }
    macro_rules! cubic8 {
        ($u:expr) => {{
            let hi = _mm256_fmadd_ps(
                a1,
                _mm256_set1_ps($u[1]),
                _mm256_mul_ps(a3, _mm256_set1_ps($u[3])),
            );
            let lo = _mm256_fmadd_ps(
                a0,
                _mm256_set1_ps($u[0]),
                _mm256_fmadd_ps(a2, _mm256_set1_ps($u[2]), v128),
            );
            _mm256_add_ps(hi, lo)
        }};
    }

    let [b0, b1, b2, b3] = &mut io;
    for (((f0, f1), f2), f3) in b0[..n]
        .iter_mut()
        .zip(&mut b1[..n])
        .zip(&mut b2[..n])
        .zip(&mut b3[..n])
    {
        let x: __m256 = unsafe {
            std::mem::transmute([f0[0], f0[1], f1[0], f1[1], f2[0], f2[1], f3[0], f3[1]])
        };
        let d0 = _mm256_sub_ps(p0, s0);
        let d1 = _mm256_sub_ps(x, s1);
        let d2 = _mm256_sub_ps(p2, s2);
        s0 = _mm256_fmadd_ps(d0, sp0, s0);
        s1 = _mm256_fmadd_ps(d1, sp1, s1);
        s2 = _mm256_fmadd_ps(d2, sp2, s2);

        let v0 = _mm256_mul_ps(d0, g0);
        let v1 = _mm256_mul_ps(d1, g1);
        let v2 = _mm256_mul_ps(d2, g2);

        let qn1 = q0;
        q0 = q2;
        q1 = qn1;
        q2 = q3;
        q3 = v1;
        a0 = v0;

        let y0 = look8!(_mm256_add_ps(a1, v128));
        let y1 = look8!(cubic8!(OD_UP1));
        let y2 = look8!(cubic8!(OD_UP2));
        let y3 = look8!(cubic8!(OD_UP3));

        let acc0 = _mm256_fmadd_ps(
            y0,
            _mm256_set1_ps(OD_C0[0]),
            _mm256_fmadd_ps(
                h0[0],
                _mm256_set1_ps(OD_C1[0]),
                _mm256_fmadd_ps(
                    h1[0],
                    _mm256_set1_ps(OD_C2[0]),
                    _mm256_mul_ps(h2[0], _mm256_set1_ps(OD_C3[0])),
                ),
            ),
        );
        let acc1 = _mm256_fmadd_ps(
            y1,
            _mm256_set1_ps(OD_C0[1]),
            _mm256_fmadd_ps(
                h0[1],
                _mm256_set1_ps(OD_C1[1]),
                _mm256_fmadd_ps(
                    h1[1],
                    _mm256_set1_ps(OD_C2[1]),
                    _mm256_mul_ps(h2[1], _mm256_set1_ps(OD_C3[1])),
                ),
            ),
        );
        let acc2 = _mm256_fmadd_ps(
            y2,
            _mm256_set1_ps(OD_C0[2]),
            _mm256_fmadd_ps(
                h0[2],
                _mm256_set1_ps(OD_C1[2]),
                _mm256_fmadd_ps(
                    h1[2],
                    _mm256_set1_ps(OD_C2[2]),
                    _mm256_mul_ps(h2[2], _mm256_set1_ps(OD_C3[2])),
                ),
            ),
        );
        let acc3 = _mm256_mul_ps(h0[3], _mm256_set1_ps(OD_C1[3]));
        h2 = h1;
        h1 = h0;
        h0 = [y0, y1, y2, y3];

        let f = _mm256_add_ps(_mm256_add_ps(acc1, acc3), _mm256_add_ps(acc0, acc2));
        a3 = a2;
        a2 = a1;
        a1 = a0;

        e0 = _mm256_fmadd_ps(_mm256_fmsub_ps(v0, v0, e0), sm0, e0);
        e1 = _mm256_fmadd_ps(_mm256_sub_ps(f, e1), sm1, e1);
        e2 = _mm256_fmadd_ps(_mm256_sub_ps(v2, e2), sm2, e2);

        p0 = d1;
        p2 = _mm256_add_ps(qn1, e1);

        let o: [f32; 8] = unsafe { std::mem::transmute(e2) };
        (*f0, *f1, *f2, *f3) = ([o[0], o[1]], [o[2], o[3]], [o[4], o[5]], [o[6], o[7]]);
    }

    let store_s = |st: &mut [&mut [[[f32; 4]; 8]; 2]; 4], blk: usize, k: usize, v: __m256| {
        let arr: [f32; 8] = unsafe { std::mem::transmute(v) };
        for lane in 0..8 {
            st[lane / 2][lane & 1][blk][k] = arr[lane];
        }
    };
    store_s(&mut states, 0, 0, p0);
    store_s(&mut states, 0, 1, p0);
    store_s(&mut states, 0, 2, p2);
    store_s(&mut states, 0, 3, p2);
    store_s(&mut states, 1, 0, s0);
    store_s(&mut states, 1, 1, s1);
    store_s(&mut states, 1, 2, s2);
    store_s(&mut states, 2, 0, q0);
    store_s(&mut states, 2, 1, q1);
    store_s(&mut states, 2, 2, q2);
    store_s(&mut states, 2, 3, q3);
    store_s(&mut states, 3, 0, a0);
    store_s(&mut states, 3, 1, a1);
    store_s(&mut states, 3, 2, a2);
    store_s(&mut states, 3, 3, a3);
    store_s(&mut states, 4, 0, e0);
    store_s(&mut states, 4, 1, e1);
    store_s(&mut states, 4, 2, e2);
    for k in 0..4 {
        store_s(&mut states, 5, k, h0[k]);
        store_s(&mut states, 6, k, h1[k]);
        store_s(&mut states, 7, k, h2[k]);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512vl,avx512dq,avx512bw")]
fn overdrive_8voice_chunk_avx512(
    mut states: [&mut [[[f32; 4]; 8]; 2]; 8],
    mut io: [&mut [[f32; 2]]; 8],
    gains: [[f32; 4]; 8],
    splits: [[f32; 4]; 8],
    smooths: [[f32; 4]; 8],
    table: &[f32; 256],
) {
    use std::arch::x86_64::*;

    let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
    if n == 0 {
        return;
    }
    let pairs: [[f32; 2]; 256] = std::array::from_fn(|i| {
        if i < 255 {
            [table[i], table[i + 1] - table[i]]
        } else {
            [table[255], 0.0]
        }
    });

    let load_p = |arr: &[[f32; 4]; 8], k: usize| -> __m512 {
        unsafe { std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| arr[lane / 2][k])) }
    };
    let load_s = |st: &[&mut [[[f32; 4]; 8]; 2]; 8], blk: usize, k: usize| -> __m512 {
        unsafe {
            std::mem::transmute(std::array::from_fn::<f32, 16, _>(|lane| {
                st[lane / 2][lane & 1][blk][k]
            }))
        }
    };

    let (sp0, sp1, sp2) = (load_p(&splits, 0), load_p(&splits, 1), load_p(&splits, 2));
    let (sm0, sm1, sm2) = (
        load_p(&smooths, 0),
        load_p(&smooths, 1),
        load_p(&smooths, 2),
    );
    let (g0, g1, g2) = (load_p(&gains, 0), load_p(&gains, 1), load_p(&gains, 2));

    let mut p0 = load_s(&states, 0, 0);
    let mut p2 = load_s(&states, 0, 2);
    let mut s0 = load_s(&states, 1, 0);
    let mut s1 = load_s(&states, 1, 1);
    let mut s2 = load_s(&states, 1, 2);
    let mut q0 = load_s(&states, 2, 0);
    let mut q1 = load_s(&states, 2, 1);
    let mut q2 = load_s(&states, 2, 2);
    let mut q3 = load_s(&states, 2, 3);
    let mut a0 = load_s(&states, 3, 0);
    let mut a1 = load_s(&states, 3, 1);
    let mut a2 = load_s(&states, 3, 2);
    let mut a3 = load_s(&states, 3, 3);
    let mut e0 = load_s(&states, 4, 0);
    let mut e1 = load_s(&states, 4, 1);
    let mut e2 = load_s(&states, 4, 2);
    let mut h0: [__m512; 4] = std::array::from_fn(|k| load_s(&states, 5, k));
    let mut h1: [__m512; 4] = std::array::from_fn(|k| load_s(&states, 6, k));
    let mut h2: [__m512; 4] = std::array::from_fn(|k| load_s(&states, 7, k));

    let zero = _mm512_setzero_ps();
    let v128 = _mm512_set1_ps(128.0);
    let v255 = _mm512_set1_ps(255.0);

    macro_rules! look16 {
        ($m:expr) => {{
            let nan_mask = _mm512_cmp_ps_mask::<_CMP_UNORD_Q>($m, $m);
            let mc =
                _mm512_mask_blend_ps(nan_mask, _mm512_max_ps(zero, _mm512_min_ps($m, v255)), v128);
            let idx = _mm512_cvttps_epi32(mc);
            let frac = _mm512_sub_ps(mc, _mm512_cvtepi32_ps(idx));
            let idxs: [u32; 16] = unsafe { std::mem::transmute(idx) };
            let mut a_arr = [0.0f32; 16];
            let mut d_arr = [0.0f32; 16];
            for k in 0..16 {
                let [a, d] = pairs[(idxs[k] as usize) & 255];
                a_arr[k] = a;
                d_arr[k] = d;
            }
            let la: __m512 = unsafe { std::mem::transmute(a_arr) };
            let ld: __m512 = unsafe { std::mem::transmute(d_arr) };
            _mm512_fmadd_ps(ld, frac, la)
        }};
    }
    macro_rules! cubic16 {
        ($u:expr) => {{
            let hi = _mm512_fmadd_ps(
                a1,
                _mm512_set1_ps($u[1]),
                _mm512_mul_ps(a3, _mm512_set1_ps($u[3])),
            );
            let lo = _mm512_fmadd_ps(
                a0,
                _mm512_set1_ps($u[0]),
                _mm512_fmadd_ps(a2, _mm512_set1_ps($u[2]), v128),
            );
            _mm512_add_ps(hi, lo)
        }};
    }

    let [b0, b1, b2, b3, b4, b5, b6, b7] = &mut io;
    for i in 0..n {
        let x: __m512 = unsafe {
            std::mem::transmute([
                b0[i][0], b0[i][1], b1[i][0], b1[i][1], b2[i][0], b2[i][1], b3[i][0], b3[i][1],
                b4[i][0], b4[i][1], b5[i][0], b5[i][1], b6[i][0], b6[i][1], b7[i][0], b7[i][1],
            ])
        };
        let d0 = _mm512_sub_ps(p0, s0);
        let d1 = _mm512_sub_ps(x, s1);
        let d2 = _mm512_sub_ps(p2, s2);
        s0 = _mm512_fmadd_ps(d0, sp0, s0);
        s1 = _mm512_fmadd_ps(d1, sp1, s1);
        s2 = _mm512_fmadd_ps(d2, sp2, s2);

        let v0 = _mm512_mul_ps(d0, g0);
        let v1 = _mm512_mul_ps(d1, g1);
        let v2 = _mm512_mul_ps(d2, g2);

        let qn1 = q0;
        q0 = q2;
        q1 = qn1;
        q2 = q3;
        q3 = v1;
        a0 = v0;

        let y0 = look16!(_mm512_add_ps(a1, v128));
        let y1 = look16!(cubic16!(OD_UP1));
        let y2 = look16!(cubic16!(OD_UP2));
        let y3 = look16!(cubic16!(OD_UP3));

        let acc0 = _mm512_fmadd_ps(
            y0,
            _mm512_set1_ps(OD_C0[0]),
            _mm512_fmadd_ps(
                h0[0],
                _mm512_set1_ps(OD_C1[0]),
                _mm512_fmadd_ps(
                    h1[0],
                    _mm512_set1_ps(OD_C2[0]),
                    _mm512_mul_ps(h2[0], _mm512_set1_ps(OD_C3[0])),
                ),
            ),
        );
        let acc1 = _mm512_fmadd_ps(
            y1,
            _mm512_set1_ps(OD_C0[1]),
            _mm512_fmadd_ps(
                h0[1],
                _mm512_set1_ps(OD_C1[1]),
                _mm512_fmadd_ps(
                    h1[1],
                    _mm512_set1_ps(OD_C2[1]),
                    _mm512_mul_ps(h2[1], _mm512_set1_ps(OD_C3[1])),
                ),
            ),
        );
        let acc2 = _mm512_fmadd_ps(
            y2,
            _mm512_set1_ps(OD_C0[2]),
            _mm512_fmadd_ps(
                h0[2],
                _mm512_set1_ps(OD_C1[2]),
                _mm512_fmadd_ps(
                    h1[2],
                    _mm512_set1_ps(OD_C2[2]),
                    _mm512_mul_ps(h2[2], _mm512_set1_ps(OD_C3[2])),
                ),
            ),
        );
        let acc3 = _mm512_mul_ps(h0[3], _mm512_set1_ps(OD_C1[3]));
        h2 = h1;
        h1 = h0;
        h0 = [y0, y1, y2, y3];

        let f = _mm512_add_ps(_mm512_add_ps(acc1, acc3), _mm512_add_ps(acc0, acc2));
        a3 = a2;
        a2 = a1;
        a1 = a0;

        e0 = _mm512_fmadd_ps(_mm512_fmsub_ps(v0, v0, e0), sm0, e0);
        e1 = _mm512_fmadd_ps(_mm512_sub_ps(f, e1), sm1, e1);
        e2 = _mm512_fmadd_ps(_mm512_sub_ps(v2, e2), sm2, e2);

        p0 = d1;
        p2 = _mm512_add_ps(qn1, e1);

        let o: [f32; 16] = unsafe { std::mem::transmute(e2) };
        b0[i] = [o[0], o[1]];
        b1[i] = [o[2], o[3]];
        b2[i] = [o[4], o[5]];
        b3[i] = [o[6], o[7]];
        b4[i] = [o[8], o[9]];
        b5[i] = [o[10], o[11]];
        b6[i] = [o[12], o[13]];
        b7[i] = [o[14], o[15]];
    }

    let store_s = |st: &mut [&mut [[[f32; 4]; 8]; 2]; 8], blk: usize, k: usize, v: __m512| {
        let arr: [f32; 16] = unsafe { std::mem::transmute(v) };
        for lane in 0..16 {
            st[lane / 2][lane & 1][blk][k] = arr[lane];
        }
    };
    store_s(&mut states, 0, 0, p0);
    store_s(&mut states, 0, 1, p0);
    store_s(&mut states, 0, 2, p2);
    store_s(&mut states, 0, 3, p2);
    store_s(&mut states, 1, 0, s0);
    store_s(&mut states, 1, 1, s1);
    store_s(&mut states, 1, 2, s2);
    store_s(&mut states, 2, 0, q0);
    store_s(&mut states, 2, 1, q1);
    store_s(&mut states, 2, 2, q2);
    store_s(&mut states, 2, 3, q3);
    store_s(&mut states, 3, 0, a0);
    store_s(&mut states, 3, 1, a1);
    store_s(&mut states, 3, 2, a2);
    store_s(&mut states, 3, 3, a3);
    store_s(&mut states, 4, 0, e0);
    store_s(&mut states, 4, 1, e1);
    store_s(&mut states, 4, 2, e2);
    for k in 0..4 {
        store_s(&mut states, 5, k, h0[k]);
        store_s(&mut states, 6, k, h1[k]);
        store_s(&mut states, 7, k, h2[k]);
    }
}

// ============================================================================
// Settled Dry/Wet Blend
// ============================================================================

/// Settled dry/wet stereo blend: `wet[i] = dry[i] * (1 - mix) + wet[i] * mix`.
///
/// Kept on original AVX2 chunked kernel: `vectorize` dispatch + AVX-512 width
/// overhead exceeds the +5% speed gate on 64–512 frame blends.
#[inline]
pub fn blend_stereo_settled(wet: &mut [[f32; 2]], dry: &[[f32; 2]], mix: f32) {
    #[cfg(target_arch = "x86_64")]
    if tier() >= Tier::Avx2 {
        // SAFETY: `tier() >= Tier::Avx2` verified avx2 + fma at runtime.
        unsafe { blend_stereo_settled_avx2(wet, dry, mix) };
        return;
    }
    let n = wet.len().min(dry.len());
    let (Some(w_all), Some(d_all)) = (wet.get_mut(..n), dry.get(..n)) else {
        return;
    };
    let inv = 1.0 - mix;
    let (w_chunks, w_rem) = w_all.as_flattened_mut().as_chunks_mut::<8>();
    let (d_chunks, d_rem) = d_all.as_flattened().as_chunks::<8>();
    for (wc, dc) in w_chunks.iter_mut().zip(d_chunks.iter()) {
        for k in 0..8 {
            wc[k] = inv
                .algebraic_mul(dc[k])
                .algebraic_add(mix.algebraic_mul(wc[k]));
        }
    }
    for (w, &d) in w_rem.iter_mut().zip(d_rem.iter()) {
        *w = inv.algebraic_mul(d).algebraic_add(mix.algebraic_mul(*w));
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn blend_stereo_settled_avx2(wet: &mut [[f32; 2]], dry: &[[f32; 2]], mix: f32) {
    use std::arch::x86_64::{__m256, _mm256_fmadd_ps, _mm256_mul_ps, _mm256_set1_ps};

    let n = wet.len().min(dry.len());
    let (Some(w_all), Some(d_all)) = (wet.get_mut(..n), dry.get(..n)) else {
        return;
    };
    let vm = _mm256_set1_ps(mix);
    let vi = _mm256_set1_ps(1.0 - mix);
    let (w_chunks, w_rem) = w_all.as_flattened_mut().as_chunks_mut::<8>();
    let (d_chunks, d_rem) = d_all.as_flattened().as_chunks::<8>();
    for (wc, dc) in w_chunks.iter_mut().zip(d_chunks.iter()) {
        let vw: __m256 = unsafe { std::mem::transmute(*wc) };
        let vd: __m256 = unsafe { std::mem::transmute(*dc) };
        let out = _mm256_fmadd_ps(vw, vm, _mm256_mul_ps(vd, vi));
        *wc = unsafe { std::mem::transmute::<__m256, [f32; 8]>(out) };
    }
    let inv = 1.0 - mix;
    for (w, &d) in w_rem.iter_mut().zip(d_rem.iter()) {
        *w = inv.algebraic_mul(d).algebraic_add(mix.algebraic_mul(*w));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::fast_tanh_f32;

    #[test]
    fn halfband2x_tanh_clip_and_colorsat_match_scalar_and_are_chunk_invariant() {
        let src: Vec<[f32; 2]> = (0..257)
            .map(|i| {
                let t = i as f32 * 0.13;
                [0.7 * t.sin(), 0.6 * (t * 1.37).cos()]
            })
            .collect();

        // 1. Tanh: whole vs 37-frame chunks bit-exact, and matches scalar within 1e-5.
        let mut whole = src.clone();
        Halfband::new(48_000).process_tanh(&mut whole, 3.0);
        let mut chunked = src.clone();
        let mut hb = Halfband::new(48_000);
        for c in chunked.chunks_mut(37) {
            hb.process_tanh(c, 3.0);
        }
        assert_eq!(
            whole, chunked,
            "Halfband::process_tanh must be bit-exact chunk invariant"
        );

        let mut scalar = src.clone();
        Halfband::new(48_000).process(&mut scalar, |[l, r]| {
            [fast_tanh_f32(3.0 * l), fast_tanh_f32(3.0 * r)]
        });
        let max_diff = whole
            .iter()
            .zip(&scalar)
            .flat_map(|(a, b)| [(a[0] - b[0]).abs(), (a[1] - b[1]).abs()])
            .fold(0.0f32, f32::max);
        assert!(max_diff < 1e-5, "tanh simd vs scalar diff {max_diff:e}");

        // 2. ColorSat char 0 with bass_saver: matches scalar within 1e-5.
        let mut cs_simd = src.clone();
        let mut sub_a = [0.0f32; 2];
        let mut dc_a = [[0.0f32; 2]; 2];
        Halfband::new(48_000).process_colorsat_char0(
            &mut cs_simd,
            3.8,
            0.3,
            0.0104,
            &mut sub_a,
            &mut dc_a,
            0.998,
        );
        let mut cs_sc = src;
        let mut sub_s = [0.0f32; 2];
        let mut dc_s = [[0.0f32; 2]; 2];
        let scale = 3.8 * (1.0 / 0.47);
        Halfband::new(48_000).process(&mut cs_sc, |[x0, x1]| {
            let s0 = sub_s[0] + (x0 - sub_s[0]) * 0.0104;
            let s1 = sub_s[1] + (x1 - sub_s[1]) * 0.0104;
            sub_s = [flush_f32(s0), flush_f32(s1)];
            let c0 = fast_tanh_f32((x0 - 0.3 * s0) * scale) * 0.47;
            let c1 = fast_tanh_f32((x1 - 0.3 * s1) * scale) * 0.47;
            let y0 = flush_f32((c0 - dc_s[0][0]) + 0.998 * dc_s[0][1]);
            let y1 = flush_f32((c1 - dc_s[1][0]) + 0.998 * dc_s[1][1]);
            dc_s = [[c0, y0], [c1, y1]];
            [y0 + 0.3 * s0, y1 + 0.3 * s1]
        });
        let cs_diff = cs_simd
            .iter()
            .zip(&cs_sc)
            .flat_map(|(a, b)| [(a[0] - b[0]).abs(), (a[1] - b[1]).abs()])
            .fold(0.0f32, f32::max);
        assert!(
            cs_diff < 1e-5,
            "colorsat char0 simd vs scalar diff {cs_diff:e}"
        );
    }

    #[test]
    fn halfband2x_4v_and_8v_batches_match_scalar_oracle() {
        let src: Vec<Vec<[f32; 2]>> = (0..8)
            .map(|v| {
                (0..128)
                    .map(|i| {
                        let t = (i as f32 + v as f32 * 5.0) * 0.14;
                        [0.65 * t.sin(), 0.55 * (t * 1.29).cos()]
                    })
                    .collect()
            })
            .collect();

        let amounts = [0.25, 0.7, 1.0, 1.8, 0.4, 2.5, 0.9, 1.4];
        let mut hbs8: [Halfband; 8] = std::array::from_fn(|_| Halfband::new(48_000));
        let mut hbs_ref = hbs8.clone();
        let mut out8 = src.clone();
        let mut out_ref = src.clone();
        {
            let [h0, h1, h2, h3, h4, h5, h6, h7] = &mut hbs8;
            let [b0, b1, b2, b3, b4, b5, b6, b7] = out8.as_mut_slice() else {
                return;
            };
            Halfband::process_clip_batch_8(
                [h0, h1, h2, h3, h4, h5, h6, h7],
                [b0, b1, b2, b3, b4, b5, b6, b7],
                amounts,
            );
        }
        for ((hb, buf), amt) in hbs_ref.iter_mut().zip(&mut out_ref).zip(amounts) {
            hb.process_clip(buf, amt);
        }
        let clip_err = out8
            .iter()
            .zip(&out_ref)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(clip_err < 1e-5, "halfband clip 8v err={clip_err:e}");

        let drives = [1.0, 1.5, 2.0, 2.8, 3.2, 4.0, 0.7, 2.2];
        let mut hbs8: [Halfband; 8] = std::array::from_fn(|_| Halfband::new(48_000));
        let mut hbs_ref = hbs8.clone();
        let mut out8 = src.clone();
        let mut out_ref = src.clone();
        {
            let [h0, h1, h2, h3, h4, h5, h6, h7] = &mut hbs8;
            let [b0, b1, b2, b3, b4, b5, b6, b7] = out8.as_mut_slice() else {
                return;
            };
            Halfband::process_tanh_batch_8(
                [h0, h1, h2, h3, h4, h5, h6, h7],
                [b0, b1, b2, b3, b4, b5, b6, b7],
                drives,
            );
        }
        for ((hb, buf), d) in hbs_ref.iter_mut().zip(&mut out_ref).zip(drives) {
            hb.process_tanh(buf, d);
        }
        let tanh_err = out8
            .iter()
            .zip(&out_ref)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(tanh_err < 1e-5, "halfband tanh 8v err={tanh_err:e}");

        let mut hbs8: [Halfband; 8] = std::array::from_fn(|_| Halfband::new(48_000));
        let mut hbs_ref = hbs8.clone();
        let mut out8 = src.clone();
        let mut out_ref = src;
        {
            let [h0, h1, h2, h3, h4, h5, h6, h7] = &mut hbs8;
            let [b0, b1, b2, b3, b4, b5, b6, b7] = out8.as_mut_slice() else {
                return;
            };
            Halfband::process_identity_batch_8(
                [h0, h1, h2, h3, h4, h5, h6, h7],
                [b0, b1, b2, b3, b4, b5, b6, b7],
            );
        }
        for (hb, buf) in hbs_ref.iter_mut().zip(&mut out_ref) {
            hb.process(buf, |f| f);
        }
        let id_err = out8
            .iter()
            .zip(&out_ref)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(id_err < 1e-5, "halfband identity 8v err={id_err:e}");
    }

    #[test]
    fn overdrive_stereo_4v_and_8v_match_scalar_oracle() {
        let table: [f32; 256] = std::array::from_fn(|i| {
            let x = (i as f32 - 128.0) / 32.0;
            x.tanh() * 0.7
        });
        let splits: [[f32; 4]; 8] =
            std::array::from_fn(|v| [0.04 + v as f32 * 0.005, 0.017, 0.0038, 0.0]);
        let smooths: [[f32; 4]; 8] =
            std::array::from_fn(|v| [0.0065, 0.12 + v as f32 * 0.01, 0.25 + v as f32 * 0.02, 0.0]);
        let gains: [[f32; 4]; 8] =
            std::array::from_fn(|v| [6.0 + v as f32 * 0.8, 0.45, 0.447, 0.0]);

        let src: Vec<Vec<[f32; 2]>> = (0..8)
            .map(|v| {
                (0..128)
                    .map(|i| {
                        let t = (i as f32 + v as f32 * 4.0) * 0.11;
                        [0.5 * t.sin(), 0.4 * (t * 1.41).cos()]
                    })
                    .collect()
            })
            .collect();

        let mut st_ref = [[[[0.0f32; 4]; 8]; 2]; 8];
        let mut out_ref = src.clone();
        for v in 0..8 {
            let mut g = gains[v];
            overdrive_stereo_chunk(
                &mut st_ref[v],
                &mut out_ref[v],
                &mut g,
                [0.0; 4],
                true,
                splits[v],
                smooths[v],
                &table,
            );
        }

        let mut st4 = [[[[0.0f32; 4]; 8]; 2]; 4];
        let mut out4: Vec<Vec<[f32; 2]>> = src[..4].to_vec();
        {
            let [s0, s1, s2, s3] = &mut st4;
            let [b0, b1, b2, b3] = out4.as_mut_slice() else {
                return;
            };
            overdrive_4voice_chunk(
                [s0, s1, s2, s3],
                [b0, b1, b2, b3],
                [gains[0], gains[1], gains[2], gains[3]],
                [splits[0], splits[1], splits[2], splits[3]],
                [smooths[0], smooths[1], smooths[2], smooths[3]],
                &table,
            );
        }
        let err4 = out4
            .iter()
            .zip(&out_ref[..4])
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err4 < 1e-5, "overdrive 4v err={err4:e}");

        let mut st8 = [[[[0.0f32; 4]; 8]; 2]; 8];
        let mut out8 = src;
        {
            let [s0, s1, s2, s3, s4, s5, s6, s7] = &mut st8;
            let [b0, b1, b2, b3, b4, b5, b6, b7] = out8.as_mut_slice() else {
                return;
            };
            overdrive_8voice_chunk(
                [s0, s1, s2, s3, s4, s5, s6, s7],
                [b0, b1, b2, b3, b4, b5, b6, b7],
                gains,
                splits,
                smooths,
                &table,
            );
        }
        let err8 = out8
            .iter()
            .zip(&out_ref)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(err8 < 1e-5, "overdrive 8v err={err8:e}");
    }

    #[test]
    fn tanh_kernel_matches_the_plain_curve_at_every_rate() {
        for rate in [44_100, 48_000, 88_200, 96_000, 176_400, 192_000] {
            let mut hb = Halfband::new(rate);
            let mut a = [[0.5f32, -0.4]; 65];
            let mut b = a;
            hb.process_tanh(&mut a, 2.5);
            Halfband::new(rate).process(&mut b, |[l, r]| {
                [fast_tanh_f32(2.5 * l), fast_tanh_f32(2.5 * r)]
            });
            let err = a
                .iter()
                .zip(&b)
                .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
                .fold(0.0f32, f32::max);
            assert!(err < 1e-5, "rate={rate} err={err:e}");
        }
    }

    #[test]
    fn portable_overdrive_4voice_and_blend_match_f64_oracle() {
        let table: [f32; 256] = std::array::from_fn(|i| ((i as f32 - 128.0) / 16.0).tanh());
        let gains = [[1.4, 0.8, 1.1, 0.0]; 4];
        let splits = [[0.2, 0.35, 0.5, 0.0]; 4];
        let smooths = [[0.15, 0.25, 0.3, 0.0]; 4];
        let src: Vec<Vec<[f32; 2]>> = (0..4)
            .map(|v| {
                (0..32)
                    .map(|i| {
                        let t = (i as f32 + v as f32 * 5.0) * 0.17;
                        [0.4 * t.sin(), -0.35 * (t * 1.23).cos()]
                    })
                    .collect()
            })
            .collect();
        let mut st_vec = [[[[0.0f32; 4]; 8]; 2]; 4];
        let mut st_ref = st_vec;
        let mut out_vec = src.clone();
        let mut out_ref = src.clone();
        {
            let [s0, s1, s2, s3] = &mut st_vec;
            let [b0, b1, b2, b3] = out_vec.as_mut_slice() else {
                return;
            };
            overdrive_4voice_chunk_vec(
                [s0, s1, s2, s3],
                [b0, b1, b2, b3],
                gains,
                splits,
                smooths,
                &table,
            );
        }
        for v in 0..4 {
            for frame in &mut out_ref[v] {
                frame[0] = od_sample_scalar(
                    &mut st_ref[v][0],
                    frame[0],
                    gains[v],
                    splits[v],
                    smooths[v],
                    &table,
                );
                frame[1] = od_sample_scalar(
                    &mut st_ref[v][1],
                    frame[1],
                    gains[v],
                    splits[v],
                    smooths[v],
                    &table,
                );
            }
        }
        let max_err = out_vec
            .iter()
            .zip(&out_ref)
            .flat_map(|(a, b)| a.iter().zip(b))
            .map(|(x, y)| {
                (f64::from(x[0]) - f64::from(y[0]))
                    .abs()
                    .max((f64::from(x[1]) - f64::from(y[1])).abs())
            })
            .fold(0.0f64, f64::max);
        assert!(
            max_err <= 1e-5,
            "overdrive_4voice_chunk_vec max_err={max_err:e}"
        );

        // blend_stereo_settled across odd & even lengths against f64 oracle
        for &n in &[1usize, 3, 7, 8, 13, 32, 65] {
            let dry: Vec<[f32; 2]> = (0..n)
                .map(|i| [0.1 + 0.01 * i as f32, -0.2 + 0.015 * i as f32])
                .collect();
            let wet0: Vec<[f32; 2]> = (0..n)
                .map(|i| [-0.3 + 0.02 * i as f32, 0.4 - 0.01 * i as f32])
                .collect();
            let mix = 0.37f32;
            let mut wet = wet0.clone();
            blend_stereo_settled(&mut wet, &dry, mix);
            for i in 0..n {
                for ch in 0..2 {
                    let want = (1.0 - f64::from(mix)) * f64::from(dry[i][ch])
                        + f64::from(mix) * f64::from(wet0[i][ch]);
                    let err = (f64::from(wet[i][ch]) - want).abs();
                    assert!(err <= 1e-5, "blend n={n} i={i} ch={ch}: err={err:e}");
                }
            }
        }
    }
}
