//! Zero-latency convolution: direct SIMD FIR for short responses (`<= 256` taps),
//! and a 128-tap direct FIR head plus non-uniformly partitioned FFT stages for
//! longer responses (Gardner 1995). A stage of block `B` delays by `B`, so it
//! may start no earlier than `B` into the response.

use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

/// Head length, in frames, for partitioned responses (`> 256` taps).
const HEAD: usize = 128;
/// Frames processed per internal chunk.
const CHUNK: usize = 128;
/// Each stage's block size and where its stretch of the response ends;
/// it starts where the one before ends. The last runs to the end.
/// Starting at `block = 128` halves early-stage FFT churn vs `block = 64`
/// while staying zero-latency behind the 128-tap SIMD FIR head.
const STAGES: [(usize, usize); 4] = [(128, 1024), (512, 4096), (2048, 16_384), (8192, usize::MAX)];
/// Maximum number of partitions accumulated in a single stack batch.
const BATCH_CAP: usize = 16;
/// A response ends where both channels stay under its peak by this much (−120 dB).
const FLOOR: f32 = 1e-6;
/// Inputs below this magnitude count as silence.
const SILENT: f32 = 1e-10;

type Spectrum = Vec<Complex<f32>>;

/// Single-allocation split (SoA) complex spectrum (`re` followed by `im`),
/// zero-padded to a multiple of 16 bins so AVX-512 (16-lane), AVX2 (8-lane),
/// and AArch64 NEON (4-lane) CMAC runs with zero scalar tail loops.
#[derive(Clone)]
struct Split {
    /// Contiguous `[re[0..stride], im[0..stride]]`.
    data: Vec<f32>,
    /// Active complex bin count (`block + 1`).
    bins: usize,
    /// Padded bin stride (`(bins + 15) & !15`).
    stride: usize,
}

impl Split {
    fn zeros(bins: usize) -> Self {
        let stride = (bins + 15) & !15;
        Self {
            data: vec![0.0; 2 * stride],
            bins,
            stride,
        }
    }

    fn of_scaled(spec: &[Complex<f32>], scale: f32) -> Self {
        let mut s = Self::zeros(spec.len());
        let (re, im) = s.split_mut();
        for ((r, i), c) in re.iter_mut().zip(im.iter_mut()).zip(spec) {
            *r = c.re * scale;
            *i = c.im * scale;
        }
        s
    }

    #[inline]
    fn re(&self) -> &[f32] {
        self.data.get(..self.stride).unwrap_or_default()
    }

    #[inline]
    fn im(&self) -> &[f32] {
        self.data.get(self.stride..).unwrap_or_default()
    }

    #[inline]
    fn split_mut(&mut self) -> (&mut [f32], &mut [f32]) {
        self.data.split_at_mut(self.stride)
    }

    fn set(&mut self, spec: &[Complex<f32>]) {
        let bins = self.bins;
        let (re, im) = self.split_mut();
        for ((r, i), c) in re.iter_mut().zip(im.iter_mut()).zip(spec) {
            *r = c.re;
            *i = c.im;
        }
        if let Some(pad_re) = re.get_mut(bins..) {
            pad_re.fill(0.0);
        }
        if let Some(pad_im) = im.get_mut(bins..) {
            pad_im.fill(0.0);
        }
    }

    fn copy_to_spec(&self, spec: &mut [Complex<f32>]) {
        let (re, im) = (self.re(), self.im());
        for ((c, &r), &i) in spec.iter_mut().zip(re).zip(im) {
            *c = Complex::new(r, i);
        }
        // DC and Nyquist are real for a real signal; drop rounding residue so the inverse is clean.
        if let Some(c) = spec.first_mut() {
            c.im = 0.0;
        }
        if let Some(c) = spec.last_mut() {
            c.im = 0.0;
        }
    }

    fn clear(&mut self) {
        self.data.fill(0.0);
    }

    #[inline]
    fn bins(&self) -> usize {
        self.bins
    }

    #[inline]
    fn stride(&self) -> usize {
        self.stride
    }

    /// Adds `h · x` over the bins in `r`.
    fn mac(&mut self, h: &Self, x: &Self, r: std::ops::Range<usize>) {
        let (ar_all, ai_all) = self.split_mut();
        let (Some(ar), Some(ai), Some(hr), Some(hi), Some(xr), Some(xi)) = (
            ar_all.get_mut(r.clone()),
            ai_all.get_mut(r.clone()),
            h.re().get(r.clone()),
            h.im().get(r.clone()),
            x.re().get(r.clone()),
            x.im().get(r),
        ) else {
            return;
        };
        kontra_dsp_core::simd::reverb::cmac_add_split(ar, ai, hr, hi, xr, xi);
    }
}

/// Adds `h · xl` into `al` and `h · xr` into `ar` loading `h` once.
fn mac_dual(
    al: &mut Split,
    ar: &mut Split,
    h: &Split,
    xl: &Split,
    xr: &Split,
    r: std::ops::Range<usize>,
) {
    let (alr_all, ali_all) = al.split_mut();
    let (arr_all, ari_all) = ar.split_mut();
    let (
        Some(alr),
        Some(ali),
        Some(arr),
        Some(ari),
        Some(hr),
        Some(hi),
        Some(xlr),
        Some(xli),
        Some(xrr),
        Some(xri),
    ) = (
        alr_all.get_mut(r.clone()),
        ali_all.get_mut(r.clone()),
        arr_all.get_mut(r.clone()),
        ari_all.get_mut(r.clone()),
        h.re().get(r.clone()),
        h.im().get(r.clone()),
        xl.re().get(r.clone()),
        xl.im().get(r.clone()),
        xr.re().get(r.clone()),
        xr.im().get(r),
    )
    else {
        return;
    };
    kontra_dsp_core::simd::reverb::cmac_add_split_dual(
        alr, ali, arr, ari, hr, hi, xlr, xli, xrr, xri,
    );
}

#[inline]
fn ring_back(next: usize, p: usize, n: usize) -> usize {
    if next >= p { next - p } else { next + n - p }
}

/// Builds pre-scaled non-zero IR partition spectra for `ir[from..to]`.
fn build_parts(
    ir: &[f32],
    block: usize,
    from: usize,
    to: usize,
    fwd: &dyn RealToComplex<f32>,
    fft_in: &mut [f32],
    scratch: &mut [Complex<f32>],
) -> Option<Vec<(usize, Split)>> {
    let tail = ir.get(block..to.min(ir.len()))?;
    let scale = 1.0 / (2 * block) as f32;
    let mut parts = Vec::new();
    for (p, chunk) in tail.chunks(block).enumerate() {
        if block + p * block < from {
            continue;
        }
        fft_in.fill(0.0);
        for (d, s) in fft_in.iter_mut().zip(chunk) {
            *d = *s;
        }
        let mut spec = fwd.make_output_vec();
        // Lengths are fixed by the plan, so this cannot fail.
        let _ = fwd.process_with_scratch(fft_in, &mut spec, scratch);
        if spec.iter().any(|c| c.norm_sqr() > 0.0) {
            parts.push((p, Split::of_scaled(&spec, scale)));
        }
    }
    if parts.is_empty() { None } else { Some(parts) }
}

/// One uniformly partitioned stretch of the response, block `block`.
struct Stage {
    block: usize,
    /// `[previous block, current block]`; the current block fills from `block`.
    buf: Vec<f32>,
    fill: usize,
    /// Output for the current block, computed when the previous block completed.
    tail: Vec<f32>,
    /// Non-zero partitions as `(age in blocks, pre-scaled spectrum)`.
    parts: Vec<(usize, Split)>,
    /// Spectra of the last `slots.len()` input blocks, newest at `slot`.
    slots: Vec<Split>,
    /// Whether each slot holds a non-zero input block spectrum.
    slot_nonzero: Vec<bool>,
    slot: usize,
    acc: Split,
    acc_nonzero: bool,
    /// Bins of `acc` (16-bin aligned) that already hold the older partitions'
    /// products: those need no newer input, so they are summed as the block fills.
    summed: usize,
    /// The transforms' side of `acc` and the slots.
    spec: Spectrum,
    fft_in: Vec<f32>,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    fwd_scratch: Spectrum,
    inv_scratch: Spectrum,
}

impl Stage {
    /// The stage for `ir[from..to]`, `from` a multiple of `block` and at least `block`.
    fn new(
        ir: &[f32],
        block: usize,
        from: usize,
        to: usize,
        planner: &mut RealFftPlanner<f32>,
    ) -> Option<Self> {
        let fwd = planner.plan_fft_forward(2 * block);
        let inv = planner.plan_fft_inverse(2 * block);
        let mut fft_in = fwd.make_input_vec();
        let mut scratch = fwd.make_scratch_vec();
        let parts = build_parts(ir, block, from, to, fwd.as_ref(), &mut fft_in, &mut scratch)?;
        let count = parts.last()?.0 + 1;
        let bins = block + 1;
        Some(Self {
            block,
            buf: vec![0.0; 2 * block],
            fill: 0,
            tail: vec![0.0; block],
            parts,
            slots: vec![Split::zeros(bins); count],
            slot_nonzero: vec![false; count],
            slot: 0,
            acc: Split::zeros(bins),
            acc_nonzero: false,
            summed: 0,
            spec: fwd.make_output_vec(),
            fft_in,
            fwd_scratch: scratch,
            inv_scratch: inv.make_scratch_vec(),
            fwd,
            inv,
        })
    }

    /// Adds this stage's output for the frames `x` to `y`.
    fn process(&mut self, x: &[f32], y: &mut [f32]) {
        let mut done = 0;
        while done < x.len() {
            let take = (self.block - self.fill).min(x.len() - done);
            let (from, to) = (self.fill, self.fill + take);
            let (Some(input), Some(out)) = (x.get(done..done + take), y.get_mut(done..done + take))
            else {
                return;
            };
            if let Some(b) = self.buf.get_mut(self.block + from..self.block + to) {
                b.copy_from_slice(input);
            }
            for (o, t) in out
                .iter_mut()
                .zip(self.tail.get(from..to).unwrap_or_default())
            {
                *o += t;
            }
            (self.fill, done) = (to, done + take);
            let raw_upto = self.acc.bins() * self.fill / self.block;
            let aligned_upto = ((raw_upto + 15) & !15).min(self.acc.stride());
            self.sum_to(aligned_upto);
            if self.fill == self.block {
                self.fill = 0;
                self.block_done();
            }
        }
    }

    /// Sums all older active partitions over `self.summed..upto` in a single
    /// register-resident multi-partition SIMD pass.
    fn sum_to(&mut self, upto: usize) {
        if upto <= self.summed {
            return;
        }
        let range = self.summed..upto;
        let n = self.slots.len();
        let next = if self.slot + 1 == n { 0 } else { self.slot + 1 };

        let (ar_all, ai_all) = self.acc.split_mut();
        let (Some(ar), Some(ai)) = (ar_all.get_mut(range.clone()), ai_all.get_mut(range.clone()))
        else {
            self.summed = upto;
            return;
        };

        let mut pairs: [kontra_dsp_core::simd::reverb::SplitCmacPair<'_>; BATCH_CAP] =
            [(&[], &[], &[], &[]); BATCH_CAP];
        let mut count = 0usize;
        for (p, h) in &self.parts {
            if *p == 0 {
                continue;
            }
            let slot_idx = ring_back(next, *p, n);
            if !self.slot_nonzero.get(slot_idx).copied().unwrap_or(false) {
                continue;
            }
            let Some(x) = self.slots.get(slot_idx) else {
                continue;
            };
            let (Some(hr), Some(hi), Some(xr), Some(xi)) = (
                h.re().get(range.clone()),
                h.im().get(range.clone()),
                x.re().get(range.clone()),
                x.im().get(range.clone()),
            ) else {
                continue;
            };
            if let Some(dst) = pairs.get_mut(count) {
                *dst = (hr, hi, xr, xi);
            }
            count += 1;
            if count == BATCH_CAP {
                kontra_dsp_core::simd::reverb::cmac_add_split_many(ar, ai, &pairs);
                self.acc_nonzero = true;
                count = 0;
            }
        }
        if count > 0
            && let Some(slice) = pairs.get(..count)
        {
            kontra_dsp_core::simd::reverb::cmac_add_split_many(ar, ai, slice);
            self.acc_nonzero = true;
        }
        self.summed = upto;
    }

    /// Turns the completed block into the output for the next block.
    fn block_done(&mut self) {
        self.sum_to(self.acc.stride());
        let n = self.slots.len();
        self.slot = if self.slot + 1 == n { 0 } else { self.slot + 1 };

        let buf_nonzero = self.buf.iter().any(|&v| v != 0.0);
        if let Some(flag) = self.slot_nonzero.get_mut(self.slot) {
            *flag = buf_nonzero;
        }
        if buf_nonzero {
            self.fft_in.copy_from_slice(&self.buf);
            let _ = self.fwd.process_with_scratch(
                &mut self.fft_in,
                &mut self.spec,
                &mut self.fwd_scratch,
            );
            if let Some(x) = self.slots.get_mut(self.slot) {
                x.set(&self.spec);
            }
            let stride = self.acc.stride();
            if let Some((0, h)) = self.parts.first()
                && let Some(x) = self.slots.get(self.slot)
            {
                self.acc.mac(h, x, 0..stride);
                self.acc_nonzero = true;
            }
        }

        if self.acc_nonzero {
            self.acc.copy_to_spec(&mut self.spec);
            let _ = self.inv.process_with_scratch(
                &mut self.spec,
                &mut self.fft_in,
                &mut self.inv_scratch,
            );
            // IR partitions were pre-scaled by `1 / (2 * block)` at build time.
            if let Some(valid) = self.fft_in.get(self.block..2 * self.block) {
                self.tail.copy_from_slice(valid);
            }
            self.acc.clear();
            self.acc_nonzero = false;
        } else {
            self.tail.fill(0.0);
        }

        self.summed = 0;
        self.buf.copy_within(self.block..2 * self.block, 0);
    }

    fn reset(&mut self) {
        self.fill = 0;
        self.slot = 0;
        self.acc.clear();
        self.acc_nonzero = false;
        self.summed = 0;
        self.buf.fill(0.0);
        self.tail.fill(0.0);
        self.slot_nonzero.fill(false);
    }
}

/// Stereo shared-IR stage: holds one copy of `parts` for identical left/right
/// responses, halving IR memory bandwidth via dual-channel multi-partition CMAC.
struct DualStage {
    block: usize,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    fill: usize,
    tail_l: Vec<f32>,
    tail_r: Vec<f32>,
    parts: Vec<(usize, Split)>,
    slots_l: Vec<Split>,
    slots_r: Vec<Split>,
    slot_nz_l: Vec<bool>,
    slot_nz_r: Vec<bool>,
    slot: usize,
    acc_l: Split,
    acc_r: Split,
    acc_nz_l: bool,
    acc_nz_r: bool,
    summed: usize,
    spec: Spectrum,
    fft_in: Vec<f32>,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    fwd_scratch: Spectrum,
    inv_scratch: Spectrum,
}

impl DualStage {
    fn new(
        ir: &[f32],
        block: usize,
        from: usize,
        to: usize,
        planner: &mut RealFftPlanner<f32>,
    ) -> Option<Self> {
        let fwd = planner.plan_fft_forward(2 * block);
        let inv = planner.plan_fft_inverse(2 * block);
        let mut fft_in = fwd.make_input_vec();
        let mut scratch = fwd.make_scratch_vec();
        let parts = build_parts(ir, block, from, to, fwd.as_ref(), &mut fft_in, &mut scratch)?;
        let count = parts.last()?.0 + 1;
        let bins = block + 1;
        Some(Self {
            block,
            buf_l: vec![0.0; 2 * block],
            buf_r: vec![0.0; 2 * block],
            fill: 0,
            tail_l: vec![0.0; block],
            tail_r: vec![0.0; block],
            parts,
            slots_l: vec![Split::zeros(bins); count],
            slots_r: vec![Split::zeros(bins); count],
            slot_nz_l: vec![false; count],
            slot_nz_r: vec![false; count],
            slot: 0,
            acc_l: Split::zeros(bins),
            acc_r: Split::zeros(bins),
            acc_nz_l: false,
            acc_nz_r: false,
            summed: 0,
            spec: fwd.make_output_vec(),
            fft_in,
            fwd_scratch: scratch,
            inv_scratch: inv.make_scratch_vec(),
            fwd,
            inv,
        })
    }

    fn process(&mut self, xl: &[f32], xr: &[f32], yl: &mut [f32], yr: &mut [f32]) {
        let mut done = 0;
        let total = xl.len().min(xr.len());
        while done < total {
            let take = (self.block - self.fill).min(total - done);
            let (from, to) = (self.fill, self.fill + take);
            let (Some(in_l), Some(in_r), Some(out_l), Some(out_r)) = (
                xl.get(done..done + take),
                xr.get(done..done + take),
                yl.get_mut(done..done + take),
                yr.get_mut(done..done + take),
            ) else {
                return;
            };
            if let Some(b) = self.buf_l.get_mut(self.block + from..self.block + to) {
                b.copy_from_slice(in_l);
            }
            if let Some(b) = self.buf_r.get_mut(self.block + from..self.block + to) {
                b.copy_from_slice(in_r);
            }
            for (o, t) in out_l
                .iter_mut()
                .zip(self.tail_l.get(from..to).unwrap_or_default())
            {
                *o += t;
            }
            for (o, t) in out_r
                .iter_mut()
                .zip(self.tail_r.get(from..to).unwrap_or_default())
            {
                *o += t;
            }
            (self.fill, done) = (to, done + take);
            let raw_upto = self.acc_l.bins() * self.fill / self.block;
            let aligned_upto = ((raw_upto + 15) & !15).min(self.acc_l.stride());
            self.sum_to(aligned_upto);
            if self.fill == self.block {
                self.fill = 0;
                self.block_done();
            }
        }
    }

    fn sum_to(&mut self, upto: usize) {
        if upto <= self.summed {
            return;
        }
        let range = self.summed..upto;
        let n = self.slots_l.len();
        let next = if self.slot + 1 == n { 0 } else { self.slot + 1 };

        let (alr_all, ali_all) = self.acc_l.split_mut();
        let (arr_all, ari_all) = self.acc_r.split_mut();
        let (Some(alr), Some(ali), Some(arr), Some(ari)) = (
            alr_all.get_mut(range.clone()),
            ali_all.get_mut(range.clone()),
            arr_all.get_mut(range.clone()),
            ari_all.get_mut(range.clone()),
        ) else {
            self.summed = upto;
            return;
        };

        let mut both: [kontra_dsp_core::simd::reverb::SplitCmacDual<'_>; BATCH_CAP] =
            [(&[], &[], &[], &[], &[], &[]); BATCH_CAP];
        let mut both_count = 0usize;

        for (p, h) in &self.parts {
            if *p == 0 {
                continue;
            }
            let idx = ring_back(next, *p, n);
            let nz_l = self.slot_nz_l.get(idx).copied().unwrap_or(false);
            let nz_r = self.slot_nz_r.get(idx).copied().unwrap_or(false);
            match (nz_l, nz_r) {
                (true, true) => {
                    let (Some(xl), Some(xr)) = (self.slots_l.get(idx), self.slots_r.get(idx))
                    else {
                        continue;
                    };
                    let (Some(hr), Some(hi), Some(xlr), Some(xli), Some(xrr), Some(xri)) = (
                        h.re().get(range.clone()),
                        h.im().get(range.clone()),
                        xl.re().get(range.clone()),
                        xl.im().get(range.clone()),
                        xr.re().get(range.clone()),
                        xr.im().get(range.clone()),
                    ) else {
                        continue;
                    };
                    if let Some(dst) = both.get_mut(both_count) {
                        *dst = (hr, hi, xlr, xli, xrr, xri);
                    }
                    both_count += 1;
                    if both_count == BATCH_CAP {
                        kontra_dsp_core::simd::reverb::cmac_add_split_dual_many(
                            alr, ali, arr, ari, &both,
                        );
                        self.acc_nz_l = true;
                        self.acc_nz_r = true;
                        both_count = 0;
                    }
                }
                (true, false) => {
                    if let Some(xl) = self.slots_l.get(idx)
                        && let (Some(hr), Some(hi), Some(xlr), Some(xli)) = (
                            h.re().get(range.clone()),
                            h.im().get(range.clone()),
                            xl.re().get(range.clone()),
                            xl.im().get(range.clone()),
                        )
                    {
                        kontra_dsp_core::simd::reverb::cmac_add_split(alr, ali, hr, hi, xlr, xli);
                        self.acc_nz_l = true;
                    }
                }
                (false, true) => {
                    if let Some(xr) = self.slots_r.get(idx)
                        && let (Some(hr), Some(hi), Some(xrr), Some(xri)) = (
                            h.re().get(range.clone()),
                            h.im().get(range.clone()),
                            xr.re().get(range.clone()),
                            xr.im().get(range.clone()),
                        )
                    {
                        kontra_dsp_core::simd::reverb::cmac_add_split(arr, ari, hr, hi, xrr, xri);
                        self.acc_nz_r = true;
                    }
                }
                (false, false) => {}
            }
        }
        if both_count > 0
            && let Some(slice) = both.get(..both_count)
        {
            kontra_dsp_core::simd::reverb::cmac_add_split_dual_many(alr, ali, arr, ari, slice);
            self.acc_nz_l = true;
            self.acc_nz_r = true;
        }
        self.summed = upto;
    }

    fn block_done(&mut self) {
        self.sum_to(self.acc_l.stride());
        let n = self.slots_l.len();
        self.slot = if self.slot + 1 == n { 0 } else { self.slot + 1 };

        let nz_l = self.buf_l.iter().any(|&v| v != 0.0);
        let nz_r = self.buf_r.iter().any(|&v| v != 0.0);
        if let Some(flag) = self.slot_nz_l.get_mut(self.slot) {
            *flag = nz_l;
        }
        if let Some(flag) = self.slot_nz_r.get_mut(self.slot) {
            *flag = nz_r;
        }

        if nz_l {
            self.fft_in.copy_from_slice(&self.buf_l);
            let _ = self.fwd.process_with_scratch(
                &mut self.fft_in,
                &mut self.spec,
                &mut self.fwd_scratch,
            );
            if let Some(x) = self.slots_l.get_mut(self.slot) {
                x.set(&self.spec);
            }
        }
        if nz_r {
            self.fft_in.copy_from_slice(&self.buf_r);
            let _ = self.fwd.process_with_scratch(
                &mut self.fft_in,
                &mut self.spec,
                &mut self.fwd_scratch,
            );
            if let Some(x) = self.slots_r.get_mut(self.slot) {
                x.set(&self.spec);
            }
        }

        let stride = self.acc_l.stride();
        if let Some((0, h)) = self.parts.first() {
            match (nz_l, nz_r) {
                (true, true) => {
                    if let (Some(xl), Some(xr)) =
                        (self.slots_l.get(self.slot), self.slots_r.get(self.slot))
                    {
                        mac_dual(&mut self.acc_l, &mut self.acc_r, h, xl, xr, 0..stride);
                        self.acc_nz_l = true;
                        self.acc_nz_r = true;
                    }
                }
                (true, false) => {
                    if let Some(xl) = self.slots_l.get(self.slot) {
                        self.acc_l.mac(h, xl, 0..stride);
                        self.acc_nz_l = true;
                    }
                }
                (false, true) => {
                    if let Some(xr) = self.slots_r.get(self.slot) {
                        self.acc_r.mac(h, xr, 0..stride);
                        self.acc_nz_r = true;
                    }
                }
                (false, false) => {}
            }
        }

        if self.acc_nz_l {
            self.acc_l.copy_to_spec(&mut self.spec);
            let _ = self.inv.process_with_scratch(
                &mut self.spec,
                &mut self.fft_in,
                &mut self.inv_scratch,
            );
            if let Some(valid) = self.fft_in.get(self.block..2 * self.block) {
                self.tail_l.copy_from_slice(valid);
            }
            self.acc_l.clear();
            self.acc_nz_l = false;
        } else {
            self.tail_l.fill(0.0);
        }

        if self.acc_nz_r {
            self.acc_r.copy_to_spec(&mut self.spec);
            let _ = self.inv.process_with_scratch(
                &mut self.spec,
                &mut self.fft_in,
                &mut self.inv_scratch,
            );
            if let Some(valid) = self.fft_in.get(self.block..2 * self.block) {
                self.tail_r.copy_from_slice(valid);
            }
            self.acc_r.clear();
            self.acc_nz_r = false;
        } else {
            self.tail_r.fill(0.0);
        }

        self.summed = 0;
        self.buf_l.copy_within(self.block..2 * self.block, 0);
        self.buf_r.copy_within(self.block..2 * self.block, 0);
    }

    fn reset(&mut self) {
        self.fill = 0;
        self.slot = 0;
        self.acc_l.clear();
        self.acc_r.clear();
        self.acc_nz_l = false;
        self.acc_nz_r = false;
        self.summed = 0;
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.tail_l.fill(0.0);
        self.tail_r.fill(0.0);
        self.slot_nz_l.fill(false);
        self.slot_nz_r.fill(false);
    }
}

/// One channel: a 128-tap direct FIR head, and the partitioned stages for the rest.
struct Mono {
    /// The head taps, last first, so a window of `line` dots with them.
    head: [f32; HEAD],
    /// The last `HEAD − 1` inputs, then the chunk being convolved.
    line: [f32; HEAD - 1 + CHUNK],
    stages: Vec<Stage>,
}

impl Mono {
    fn new(ir: &[f32], planner: &mut RealFftPlanner<f32>) -> Self {
        let mut head = [0.0; HEAD];
        for (h, t) in head.iter_mut().rev().zip(ir) {
            *h = *t;
        }
        let mut from = HEAD;
        let mut stages = Vec::new();
        for (block, to) in STAGES {
            stages.extend(Stage::new(ir, block, from, to, planner));
            from = to;
        }
        Self {
            head,
            line: [0.0; HEAD - 1 + CHUNK],
            stages,
        }
    }

    /// Convolves `io`, at most [`CHUNK`] frames, in place.
    fn process(&mut self, io: &mut [f32]) {
        let n = io.len().min(CHUNK);
        let Some(fresh) = self.line.get_mut(HEAD - 1..HEAD - 1 + n) else {
            return;
        };
        fresh.copy_from_slice(io.get(..n).unwrap_or_default());
        let mut out = [0.0; CHUNK];
        let out = out.get_mut(..n).unwrap_or_default();
        kontra_dsp_core::simd::reverb::fir_head_128_block(&self.line, &self.head, out);
        for s in &mut self.stages {
            s.process(io, out);
        }
        io.get_mut(..n).unwrap_or_default().copy_from_slice(out);
        self.line.copy_within(n..n + HEAD - 1, 0);
    }

    fn reset(&mut self) {
        self.line.fill(0.0);
        for s in &mut self.stages {
            s.reset();
        }
    }
}

/// Stereo pair sharing an identical impulse response (`left == right`).
struct DualMono {
    head: [f32; HEAD],
    line_l: [f32; HEAD - 1 + CHUNK],
    line_r: [f32; HEAD - 1 + CHUNK],
    stages: Vec<DualStage>,
}

impl DualMono {
    fn new(ir: &[f32], planner: &mut RealFftPlanner<f32>) -> Self {
        let mut head = [0.0; HEAD];
        for (h, t) in head.iter_mut().rev().zip(ir) {
            *h = *t;
        }
        let mut from = HEAD;
        let mut stages = Vec::new();
        for (block, to) in STAGES {
            stages.extend(DualStage::new(ir, block, from, to, planner));
            from = to;
        }
        Self {
            head,
            line_l: [0.0; HEAD - 1 + CHUNK],
            line_r: [0.0; HEAD - 1 + CHUNK],
            stages,
        }
    }

    fn process(&mut self, io_l: &mut [f32], io_r: &mut [f32]) {
        let n = io_l.len().min(io_r.len()).min(CHUNK);
        let (Some(fresh_l), Some(fresh_r)) = (
            self.line_l.get_mut(HEAD - 1..HEAD - 1 + n),
            self.line_r.get_mut(HEAD - 1..HEAD - 1 + n),
        ) else {
            return;
        };
        fresh_l.copy_from_slice(io_l.get(..n).unwrap_or_default());
        fresh_r.copy_from_slice(io_r.get(..n).unwrap_or_default());
        let mut out_l = [0.0; CHUNK];
        let mut out_r = [0.0; CHUNK];
        let out_l = out_l.get_mut(..n).unwrap_or_default();
        let out_r = out_r.get_mut(..n).unwrap_or_default();
        kontra_dsp_core::simd::reverb::fir_head_128_block(&self.line_l, &self.head, out_l);
        kontra_dsp_core::simd::reverb::fir_head_128_block(&self.line_r, &self.head, out_r);
        for s in &mut self.stages {
            s.process(io_l, io_r, out_l, out_r);
        }
        io_l.get_mut(..n).unwrap_or_default().copy_from_slice(out_l);
        io_r.get_mut(..n).unwrap_or_default().copy_from_slice(out_r);
        self.line_l.copy_within(n..n + HEAD - 1, 0);
        self.line_r.copy_within(n..n + HEAD - 1, 0);
    }

    fn reset(&mut self) {
        self.line_l.fill(0.0);
        self.line_r.fill(0.0);
        for s in &mut self.stages {
            s.reset();
        }
    }
}

/// Direct stereo FIR for short responses (`<= 64`, `<= 128`, or `<= 256` taps),
/// avoiding all FFT transforms and ring buffers.
struct DirectFir<const N: usize> {
    head_l: [f32; N],
    head_r: [f32; N],
    line_l: Vec<f32>,
    line_r: Vec<f32>,
}

impl<const N: usize> DirectFir<N> {
    fn new(left: &[f32], right: &[f32]) -> Self {
        let mut head_l = [0.0; N];
        for (h, t) in head_l.iter_mut().rev().zip(left) {
            *h = *t;
        }
        let mut head_r = [0.0; N];
        for (h, t) in head_r.iter_mut().rev().zip(right) {
            *h = *t;
        }
        Self {
            head_l,
            head_r,
            line_l: vec![0.0; N - 1 + CHUNK],
            line_r: vec![0.0; N - 1 + CHUNK],
        }
    }

    fn reset(&mut self) {
        self.line_l.fill(0.0);
        self.line_r.fill(0.0);
    }
}

impl DirectFir<64> {
    fn process(&mut self, io_l: &mut [f32], io_r: &mut [f32]) {
        let n = io_l.len().min(io_r.len()).min(CHUNK);
        let (Some(fl), Some(fr)) = (
            self.line_l.get_mut(63..63 + n),
            self.line_r.get_mut(63..63 + n),
        ) else {
            return;
        };
        fl.copy_from_slice(io_l.get(..n).unwrap_or_default());
        fr.copy_from_slice(io_r.get(..n).unwrap_or_default());
        kontra_dsp_core::simd::reverb::fir_head_block(
            &self.line_l,
            &self.head_l,
            io_l.get_mut(..n).unwrap_or_default(),
        );
        kontra_dsp_core::simd::reverb::fir_head_block(
            &self.line_r,
            &self.head_r,
            io_r.get_mut(..n).unwrap_or_default(),
        );
        self.line_l.copy_within(n..n + 63, 0);
        self.line_r.copy_within(n..n + 63, 0);
    }
}

impl DirectFir<128> {
    fn process(&mut self, io_l: &mut [f32], io_r: &mut [f32]) {
        let n = io_l.len().min(io_r.len()).min(CHUNK);
        let (Some(fl), Some(fr)) = (
            self.line_l.get_mut(127..127 + n),
            self.line_r.get_mut(127..127 + n),
        ) else {
            return;
        };
        fl.copy_from_slice(io_l.get(..n).unwrap_or_default());
        fr.copy_from_slice(io_r.get(..n).unwrap_or_default());
        kontra_dsp_core::simd::reverb::fir_head_128_block(
            &self.line_l,
            &self.head_l,
            io_l.get_mut(..n).unwrap_or_default(),
        );
        kontra_dsp_core::simd::reverb::fir_head_128_block(
            &self.line_r,
            &self.head_r,
            io_r.get_mut(..n).unwrap_or_default(),
        );
        self.line_l.copy_within(n..n + 127, 0);
        self.line_r.copy_within(n..n + 127, 0);
    }
}

impl DirectFir<256> {
    fn process(&mut self, io_l: &mut [f32], io_r: &mut [f32]) {
        let n = io_l.len().min(io_r.len()).min(CHUNK);
        let (Some(fl), Some(fr)) = (
            self.line_l.get_mut(255..255 + n),
            self.line_r.get_mut(255..255 + n),
        ) else {
            return;
        };
        fl.copy_from_slice(io_l.get(..n).unwrap_or_default());
        fr.copy_from_slice(io_r.get(..n).unwrap_or_default());
        kontra_dsp_core::simd::reverb::fir_head_256_block(
            &self.line_l,
            &self.head_l,
            io_l.get_mut(..n).unwrap_or_default(),
        );
        kontra_dsp_core::simd::reverb::fir_head_256_block(
            &self.line_r,
            &self.head_r,
            io_r.get_mut(..n).unwrap_or_default(),
        );
        self.line_l.copy_within(n..n + 255, 0);
        self.line_r.copy_within(n..n + 255, 0);
    }
}

/// Sixteen running sums: four vector registers of independent chains, so the
/// adds overlap instead of waiting on each other (float addition order keeps
/// the compiler from splitting one sum itself).
pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (a16, a_rest) = a.as_chunks::<16>();
    let (b16, b_rest) = b.as_chunks::<16>();
    let mut lanes = [0.0f32; 16];
    for (x, y) in a16.iter().zip(b16) {
        for ((l, x), y) in lanes.iter_mut().zip(x).zip(y) {
            *l += x * y;
        }
    }
    let rest: f32 = a_rest.iter().zip(b_rest).map(|(x, y)| x * y).sum();
    // Halves added as vectors: a short tree, not sixteen scalar adds in a row.
    let (lo, hi) = lanes.split_at(8);
    let mut s8 = [0.0f32; 8];
    for ((s, x), y) in s8.iter_mut().zip(lo).zip(hi) {
        *s = x + y;
    }
    let (lo, hi) = s8.split_at(4);
    let mut s4 = [0.0f32; 4];
    for ((s, x), y) in s4.iter_mut().zip(lo).zip(hi) {
        *s = x + y;
    }
    let [a, b, c, d] = s4;
    (a + c) + (b + d) + rest
}

enum Channels {
    /// Empty (all-zero) impulse response.
    Empty,
    /// Direct 64-tap stereo FIR (`taps <= 64`, zero FFTs).
    Fir64(Box<DirectFir<64>>),
    /// Direct 128-tap stereo FIR (`65..=128` taps, zero FFTs).
    Fir128(Box<DirectFir<128>>),
    /// Direct 256-tap stereo FIR (`129..=256` taps, zero FFTs).
    Fir256(Box<DirectFir<256>>),
    /// Independent stereo partitioned IRs (`left != right`, `taps > 256`).
    Stereo { left: Box<Mono>, right: Box<Mono> },
    /// Identical partitioned IR on both channels (`left == right`, `taps > 256`).
    Shared(Box<DualMono>),
}

impl Channels {
    fn reset(&mut self) {
        match self {
            Self::Empty => {}
            Self::Fir64(f) => f.reset(),
            Self::Fir128(f) => f.reset(),
            Self::Fir256(f) => f.reset(),
            Self::Stereo { left, right } => {
                left.reset();
                right.reset();
            }
            Self::Shared(dual) => dual.reset(),
        }
    }
}

/// Stereo convolver: input L is convolved with `left`, input R with `right`.
pub struct Convolver {
    channels: Channels,
    taps: usize,
    /// Consecutive frames whose input was silent.
    quiet: usize,
    /// True when all internal buffers and tails are exact zero and can be
    /// bypassed on exact-zero input chunks.
    asleep: bool,
    /// Optional runtime `S.Rate` downsampling divider (`<= 1.0`, default `1.0`).
    srate: f32,
    srate_accum: f32,
    srate_hold: [f32; 2],
}

impl Convolver {
    /// Builds the convolver from one impulse response per channel, each cut
    /// where both fall under [`FLOOR`] of the peak. Allocates; not real-time.
    pub fn new(left: &[f32], right: &[f32]) -> Self {
        let peak = left.iter().chain(right).fold(0.0f32, |m, x| m.max(x.abs()));
        let end = |c: &[f32]| {
            c.iter()
                .rposition(|x| x.abs() >= peak * FLOOR)
                .map_or(0, |i| i + 1)
        };
        let len = end(left).max(end(right));
        let (left, right) = (
            left.get(..len.min(left.len())).unwrap_or_default(),
            right.get(..len.min(right.len())).unwrap_or_default(),
        );
        let taps = left.len().max(right.len());
        let channels = if taps == 0 {
            Channels::Empty
        } else if taps <= 64 {
            Channels::Fir64(Box::new(DirectFir::new(left, right)))
        } else if taps <= 128 {
            Channels::Fir128(Box::new(DirectFir::new(left, right)))
        } else if taps <= 256 {
            Channels::Fir256(Box::new(DirectFir::new(left, right)))
        } else {
            let mut planner = RealFftPlanner::<f32>::new();
            if left == right {
                Channels::Shared(Box::new(DualMono::new(left, &mut planner)))
            } else {
                Channels::Stereo {
                    left: Box::new(Mono::new(left, &mut planner)),
                    right: Box::new(Mono::new(right, &mut planner)),
                }
            }
        };
        Self {
            channels,
            taps,
            quiet: 0,
            asleep: true,
            srate: 1.0,
            srate_accum: 0.0,
            srate_hold: [0.0; 2],
        }
    }

    /// Builds a [`Convolver`] after offline shaping with [`crate::shape::IrShapeParams`]
    /// (`S.Rate`, `IRC_ER_LR_BOUNDARY`, early/late cuts, envelope, reverse, predelay).
    #[must_use]
    pub fn from_shaped(
        left: &[f32],
        right: &[f32],
        rate: u32,
        params: &crate::shape::IrShapeParams,
        max_frames: usize,
    ) -> Self {
        let (l, r) = crate::shape::shape_stereo_ir(left, right, rate, params, max_frames);
        Self::new(&l, &r)
    }

    /// Sets an optional runtime `S.Rate` downsampling divider (`0.05..=1.0`, `1.0` = native).
    pub fn set_srate(&mut self, srate: f32) {
        self.srate = srate.clamp(0.05, 1.0);
    }

    /// Convolves `io` in place with zero latency. Real-time safe.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        for chunk in io.chunks_mut(CHUNK) {
            let n = chunk.len();
            let (mut l, mut r) = ([0.0; CHUNK], [0.0; CHUNK]);
            let mut peak = 0.0f32;
            for ((frame, lv), rv) in chunk.iter().zip(&mut l).zip(&mut r) {
                let [fl, fr] = *frame;
                *lv = fl;
                *rv = fr;
                peak = peak.max(fl.abs()).max(fr.abs());
            }
            let any_loud = peak >= SILENT;
            if !any_loud {
                self.quiet = self.quiet.saturating_add(n);
            } else {
                // Count trailing silent frames after the last audible frame.
                let trailing = chunk
                    .iter()
                    .rev()
                    .take_while(|f| f[0].abs() < SILENT && f[1].abs() < SILENT)
                    .count();
                self.quiet = trailing;
            }
            let all_zero = peak == 0.0;
            if all_zero && self.asleep {
                if self.srate < 0.999 && (self.srate_hold[0] != 0.0 || self.srate_hold[1] != 0.0) {
                    for frame in chunk.iter_mut() {
                        self.srate_accum += self.srate;
                        if self.srate_accum >= 1.0 {
                            self.srate_accum -= 1.0;
                            self.srate_hold = [0.0, 0.0];
                        }
                        *frame = self.srate_hold;
                    }
                }
                continue;
            }
            if !all_zero {
                self.asleep = false;
            }
            let ls = l.get_mut(..n).unwrap_or_default();
            let rs = r.get_mut(..n).unwrap_or_default();
            match &mut self.channels {
                Channels::Empty => {
                    ls.fill(0.0);
                    rs.fill(0.0);
                }
                Channels::Fir64(f) => f.process(ls, rs),
                Channels::Fir128(f) => f.process(ls, rs),
                Channels::Fir256(f) => f.process(ls, rs),
                Channels::Stereo { left, right } => {
                    left.process(ls);
                    right.process(rs);
                }
                Channels::Shared(dual) => dual.process(ls, rs),
            }
            if !any_loud && self.quiet >= self.taps {
                self.channels.reset();
                self.asleep = true;
            }
            if self.srate < 0.999 {
                for ((frame, lv), rv) in chunk.iter_mut().zip(l).zip(r) {
                    self.srate_accum += self.srate;
                    if self.srate_accum >= 1.0 {
                        self.srate_accum -= 1.0;
                        self.srate_hold = [lv, rv];
                    }
                    *frame = self.srate_hold;
                }
            } else {
                for ((frame, l), r) in chunk.iter_mut().zip(l).zip(r) {
                    *frame = [l, r];
                }
            }
        }
    }

    /// The longest response's length, frames: how long silent input still rings.
    #[must_use]
    pub fn taps(&self) -> usize {
        self.taps
    }

    /// True once the input has been silent for at least the IR length, so no tail is left.
    pub fn is_silent(&self) -> bool {
        self.quiet >= self.taps
    }

    /// Clears all history and tails.
    pub fn reset(&mut self) {
        self.channels.reset();
        self.quiet = 0;
        self.asleep = true;
        self.srate_accum = 0.0;
        self.srate_hold = [0.0; 2];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stage_matches_direct_convolution_at_unity() {
        // A response reaching the last stage, and a noise input.
        let mut seed = 1u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        let ir: Vec<f32> = (0..40_000).map(|_| noise() * 0.01).collect();
        let input: Vec<f32> = (0..50_000).map(|_| noise()).collect();
        let mut c = Convolver::new(&ir, &ir);
        let mut io: Vec<[f32; 2]> = input.iter().map(|&x| [x, x]).collect();
        for block in io.chunks_mut(256) {
            c.process(block);
        }
        for n in [
            0, 63, 64, 511, 512, 2_047, 2_048, 8_191, 8_192, 25_000, 32_767, 32_768, 45_000, 49_999,
        ] {
            let direct: f32 = (0..=n.min(ir.len() - 1))
                .map(|k| ir[k] * input[n - k])
                .sum();
            assert!(
                (io[n][0] - direct).abs() < 1e-4,
                "{n}: {} vs {direct}",
                io[n][0]
            );
        }
    }

    #[test]
    fn a_tail_under_the_floor_is_cut() {
        let mut ir = vec![1.0, 0.5, 1e-3];
        ir.extend([1e-7; 10_000]);
        assert_eq!(Convolver::new(&ir, &[0.0]).taps(), 3);
    }

    #[test]
    fn shaped_ir_and_runtime_srate_work_cleanly() {
        let mut ir = vec![0.0f32; 4800];
        ir[0] = 1.0;
        let params = crate::shape::IrShapeParams {
            srate: 1.0,
            predelay_ms: 10.0,
            envelope: crate::shape::IrEnvelope {
                decay_ms: 40.0,
                ..crate::shape::IrEnvelope::default()
            },
            ..crate::shape::IrShapeParams::default()
        };
        let mut conv = Convolver::from_shaped(&ir, &ir, 48_000, &params, 24_000);
        let mut io = vec![[0.0f32; 2]; 1024];
        io[0] = [1.0, 1.0];
        conv.process(&mut io);
        // 10 ms predelay @ 48kHz shifts onset to ~480 frames.
        let peak_idx = io
            .iter()
            .enumerate()
            .max_by(|a, b| a.1[0].abs().total_cmp(&b.1[0].abs()))
            .map_or(0, |(i, _)| i);
        assert!((peak_idx as isize - 480).abs() <= 4, "peak_idx={peak_idx}");

        conv.reset();
        conv.set_srate(0.5);
        let mut io2 = vec![[0.25f32; 2]; 512];
        conv.process(&mut io2);
        assert!(io2.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn short_fir_tiers_and_sleep_wakeup_match_f64_oracle() {
        let mut seed = 0x1234_5678u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
        };

        // Cover Fir64 (37), Fir128 (100), Fir256 (240), Stereo (1500, L!=R), Shared (1500, L==R).
        for (taps, stereo_diff) in [
            (37usize, true),
            (100, false),
            (240, true),
            (1500, true),
            (1500, false),
        ] {
            let ir_l: Vec<f32> = (0..taps).map(|_| noise() * 0.05).collect();
            let ir_r: Vec<f32> = if stereo_diff {
                (0..taps).map(|_| noise() * 0.05).collect()
            } else {
                ir_l.clone()
            };

            // Burst -> silence past taps (triggers asleep) -> second burst.
            let total = taps + 2048;
            let mut in_l = vec![0.0f32; total];
            let mut in_r = vec![0.0f32; total];
            for i in 0..320 {
                if let Some(v) = in_l.get_mut(i) {
                    *v = noise();
                }
                if let Some(v) = in_r.get_mut(i) {
                    *v = noise();
                }
            }
            for i in (taps + 1024)..(taps + 1344) {
                if let Some(v) = in_l.get_mut(i) {
                    *v = noise();
                }
                if let Some(v) = in_r.get_mut(i) {
                    *v = noise();
                }
            }

            let mut io: Vec<[f32; 2]> = in_l.iter().zip(&in_r).map(|(&l, &r)| [l, r]).collect();
            let mut conv = Convolver::new(&ir_l, &ir_r);
            for block in io.chunks_mut(64) {
                conv.process(block);
            }

            // Verify against independent f64 direct convolution oracle.
            for n in (0..total).step_by(17) {
                let mut want_l = 0.0f64;
                let mut want_r = 0.0f64;
                let k_max = n.min(taps - 1);
                for k in 0..=k_max {
                    if let (Some(&hl), Some(&hr), Some(&xl), Some(&xr)) =
                        (ir_l.get(k), ir_r.get(k), in_l.get(n - k), in_r.get(n - k))
                    {
                        want_l += f64::from(hl) * f64::from(xl);
                        want_r += f64::from(hr) * f64::from(xr);
                    }
                }
                let got = io.get(n).copied().unwrap_or([0.0, 0.0]);
                assert!(
                    (f64::from(got[0]) - want_l).abs() < 1e-4,
                    "taps={taps} diff={stereo_diff} L@{n}: {} vs {want_l}",
                    got[0]
                );
                assert!(
                    (f64::from(got[1]) - want_r).abs() < 1e-4,
                    "taps={taps} diff={stereo_diff} R@{n}: {} vs {want_r}",
                    got[1]
                );
            }
        }
    }
}
