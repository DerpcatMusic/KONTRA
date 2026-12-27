//! Zero-latency convolution: direct SIMD FIR for short responses (`<= 256` taps),
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;
const HEAD: usize = 128;
const CHUNK: usize = 128;
const STAGES: [(usize, usize); 4] = [(128, 1024), (512, 4096), (2048, 16_384), (8192, usize::MAX)];
const BATCH_CAP: usize = 16;
const FLOOR: f32 = 1e-6;
const SILENT: f32 = 1e-10;
type Spectrum = Vec<Complex<f32>>;

/// Touches one element per 4 KiB page off the audio thread so the OS commits
/// physical pages at construction time instead of taking minor page faults in
/// `Convolver::process`.
fn prefault_f32(buf: &mut [f32]) {
    let mut i = 0;
    while i < buf.len() {
        if let Some(slot) = buf.get_mut(i) {
            *slot = 1.0;
        }
        i += 1024;
    }
    if let Some(last) = buf.last_mut() {
        *last = 1.0;
    }
    std::hint::black_box(buf.as_ptr());
    i = 0;
    while i < buf.len() {
        if let Some(slot) = buf.get_mut(i) {
            *slot = 0.0;
        }
        i += 1024;
    }
    if let Some(last) = buf.last_mut() {
        *last = 0.0;
    }
}

fn prefault_complex(buf: &mut [Complex<f32>]) {
    let mut i = 0;
    while i < buf.len() {
        if let Some(slot) = buf.get_mut(i) {
            slot.re = 1.0;
        }
        i += 512;
    }
    if let Some(last) = buf.last_mut() {
        last.re = 1.0;
    }
    std::hint::black_box(buf.as_ptr());
    i = 0;
    while i < buf.len() {
        if let Some(slot) = buf.get_mut(i) {
            slot.re = 0.0;
        }
        i += 512;
    }
    if let Some(last) = buf.last_mut() {
        last.re = 0.0;
    }
}

#[derive(Clone)]
struct Split {
    data: Vec<f32>,
    bins: usize,
    stride: usize,
}
impl Split {
    fn zeros(bins: usize) -> Self {
        let stride = (bins + 15) & !15;
        let mut data = vec![0.0; 2 * stride];
        prefault_f32(&mut data);
        Self { data, bins, stride }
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
        let _ = fwd.process_with_scratch(fft_in, &mut spec, scratch);
        if spec.iter().any(|c| c.norm_sqr() > 0.0) {
            parts.push((p, Split::of_scaled(&spec, scale)));
        }
    }
    if parts.is_empty() { None } else { Some(parts) }
}
struct Stage {
    block: usize,
    init_fill: usize,
    split_fft: bool,
    buf: Vec<f32>,
    fwd_buf: Vec<f32>,
    fwd_pending: bool,
    fill: usize,
    tail: Vec<f32>,
    parts: Vec<(usize, Split)>,
    slots: Vec<Split>,
    slot_nonzero: Vec<bool>,
    slot: usize,
    acc: Split,
    acc_nonzero: bool,
    summed: usize,
    spec: Spectrum,
    fft_in: Vec<f32>,
    fwd: Arc<dyn RealToComplex<f32>>,
    inv: Arc<dyn ComplexToReal<f32>>,
    fwd_scratch: Spectrum,
    inv_scratch: Spectrum,
}
impl Stage {
    fn new(
        ir: &[f32],
        block: usize,
        from: usize,
        to: usize,
        init_fill: usize,
        planner: &mut RealFftPlanner<f32>,
    ) -> Option<Self> {
        let fwd = planner.plan_fft_forward(2 * block);
        let inv = planner.plan_fft_inverse(2 * block);
        let mut fft_in = fwd.make_input_vec();
        let mut scratch = fwd.make_scratch_vec();
        let parts = build_parts(ir, block, from, to, fwd.as_ref(), &mut fft_in, &mut scratch)?;
        let count = parts.last()?.0 + 1;
        let bins = block + 1;
        let split_fft = block >= 4 * CHUNK && parts.first().is_none_or(|(p, _)| *p > 0);
        let init_fill = if split_fft { init_fill % block } else { 0 };
        let mut buf = vec![0.0; 2 * block];
        let mut fwd_buf = if split_fft {
            vec![0.0; 2 * block]
        } else {
            Vec::new()
        };
        let mut tail = vec![0.0; block];
        let mut spec = fwd.make_output_vec();
        let mut inv_scratch = inv.make_scratch_vec();
        prefault_f32(&mut buf);
        prefault_f32(&mut fwd_buf);
        prefault_f32(&mut tail);
        prefault_f32(&mut fft_in);
        prefault_complex(&mut spec);
        prefault_complex(&mut scratch);
        prefault_complex(&mut inv_scratch);
        let slots = (0..count).map(|_| Split::zeros(bins)).collect();
        Some(Self {
            block,
            init_fill,
            split_fft,
            buf,
            fwd_buf,
            fwd_pending: false,
            fill: init_fill,
            tail,
            parts,
            slots,
            slot_nonzero: vec![false; count],
            slot: 0,
            acc: Split::zeros(bins),
            acc_nonzero: false,
            summed: 0,
            spec,
            fft_in,
            fwd_scratch: scratch,
            inv_scratch,
            fwd,
            inv,
        })
    }
    fn set_phase_stagger(&mut self, stagger: usize) {
        if self.split_fft {
            self.init_fill = stagger % self.block;
            self.reset();
        }
    }
    fn run_split_fwd(&mut self) {
        self.fwd_pending = false;
        let n = self.slots.len();
        self.slot = if self.slot + 1 == n { 0 } else { self.slot + 1 };
        let buf_nonzero = self.fwd_buf.iter().any(|&v| v != 0.0);
        if let Some(flag) = self.slot_nonzero.get_mut(self.slot) {
            *flag = buf_nonzero;
        }
        if buf_nonzero {
            self.fft_in.copy_from_slice(&self.fwd_buf);
            let _ = self.fwd.process_with_scratch(
                &mut self.fft_in,
                &mut self.spec,
                &mut self.fwd_scratch,
            );
            if let Some(x) = self.slots.get_mut(self.slot) {
                x.set(&self.spec);
            }
        }
    }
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
            if self.split_fft {
                // Separate the forward FFT (at fill >= CHUNK), CMAC accumulation
                // (CHUNK..block-CHUNK), and inverse FFT (at fill == block) onto
                // disjoint 128-frame blocks so no single block runs both FFTs.
                if self.fwd_pending && self.fill >= CHUNK {
                    self.run_split_fwd();
                }
                if !self.fwd_pending && self.fill > CHUNK && self.fill < self.block {
                    let sum_span = self.block - 2 * CHUNK;
                    let progress = (self.fill - CHUNK).min(sum_span);
                    let raw_upto = self.acc.bins() * progress / sum_span;
                    let aligned_upto = ((raw_upto + 15) & !15).min(self.acc.stride());
                    self.sum_to(aligned_upto);
                }
                if self.fill == self.block {
                    self.fill = 0;
                    self.block_done_split();
                }
            } else {
                let raw_upto = self.acc.bins() * self.fill / self.block;
                let aligned_upto = ((raw_upto + 15) & !15).min(self.acc.stride());
                self.sum_to(aligned_upto);
                if self.fill == self.block {
                    self.fill = 0;
                    self.block_done();
                }
            }
        }
    }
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
    fn block_done_split(&mut self) {
        if self.fwd_pending {
            self.run_split_fwd();
        }
        self.sum_to(self.acc.stride());
        if self.acc_nonzero {
            self.acc.copy_to_spec(&mut self.spec);
            let _ = self.inv.process_with_scratch(
                &mut self.spec,
                &mut self.fft_in,
                &mut self.inv_scratch,
            );
            if let Some(valid) = self.fft_in.get(self.block..2 * self.block) {
                self.tail.copy_from_slice(valid);
            }
            self.acc.clear();
            self.acc_nonzero = false;
        } else {
            self.tail.fill(0.0);
        }
        self.summed = 0;
        self.fwd_buf.copy_from_slice(&self.buf);
        self.fwd_pending = true;
        self.buf.copy_within(self.block..2 * self.block, 0);
    }
    fn reset(&mut self) {
        self.fill = self.init_fill;
        self.slot = 0;
        self.fwd_pending = false;
        self.acc.clear();
        self.acc_nonzero = false;
        self.summed = 0;
        self.buf.fill(0.0);
        self.fwd_buf.fill(0.0);
        self.tail.fill(0.0);
        self.slot_nonzero.fill(false);
    }
}
struct DualStage {
    block: usize,
    init_fill: usize,
    split_fft: bool,
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    fwd_buf_l: Vec<f32>,
    fwd_buf_r: Vec<f32>,
    /// `0` = none pending, `2` = L+R fwd pending, `1` = R fwd pending.
    fwd_state: u8,
    fill: usize,
    tail_l: Vec<f32>,
    tail_r: Vec<f32>,
    next_tail_l: Vec<f32>,
    inv_l_done: bool,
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
        init_fill: usize,
        planner: &mut RealFftPlanner<f32>,
    ) -> Option<Self> {
        let fwd = planner.plan_fft_forward(2 * block);
        let inv = planner.plan_fft_inverse(2 * block);
        let mut fft_in = fwd.make_input_vec();
        let mut scratch = fwd.make_scratch_vec();
        let parts = build_parts(ir, block, from, to, fwd.as_ref(), &mut fft_in, &mut scratch)?;
        let count = parts.last()?.0 + 1;
        let bins = block + 1;
        let split_fft = block >= 4 * CHUNK && parts.first().is_none_or(|(p, _)| *p > 0);
        let init_fill = if split_fft { init_fill % block } else { 0 };
        let mut buf_l = vec![0.0; 2 * block];
        let mut buf_r = vec![0.0; 2 * block];
        let mut fwd_buf_l = if split_fft {
            vec![0.0; 2 * block]
        } else {
            Vec::new()
        };
        let mut fwd_buf_r = if split_fft {
            vec![0.0; 2 * block]
        } else {
            Vec::new()
        };
        let mut tail_l = vec![0.0; block];
        let mut tail_r = vec![0.0; block];
        let mut next_tail_l = if split_fft {
            vec![0.0; block]
        } else {
            Vec::new()
        };
        let mut spec = fwd.make_output_vec();
        let mut inv_scratch = inv.make_scratch_vec();
        prefault_f32(&mut buf_l);
        prefault_f32(&mut buf_r);
        prefault_f32(&mut fwd_buf_l);
        prefault_f32(&mut fwd_buf_r);
        prefault_f32(&mut tail_l);
        prefault_f32(&mut tail_r);
        prefault_f32(&mut next_tail_l);
        prefault_f32(&mut fft_in);
        prefault_complex(&mut spec);
        prefault_complex(&mut scratch);
        prefault_complex(&mut inv_scratch);
        let slots_l = (0..count).map(|_| Split::zeros(bins)).collect();
        let slots_r = (0..count).map(|_| Split::zeros(bins)).collect();
        Some(Self {
            block,
            init_fill,
            split_fft,
            buf_l,
            buf_r,
            fwd_buf_l,
            fwd_buf_r,
            fwd_state: 0,
            fill: init_fill,
            tail_l,
            tail_r,
            next_tail_l,
            inv_l_done: false,
            parts,
            slots_l,
            slots_r,
            slot_nz_l: vec![false; count],
            slot_nz_r: vec![false; count],
            slot: 0,
            acc_l: Split::zeros(bins),
            acc_r: Split::zeros(bins),
            acc_nz_l: false,
            acc_nz_r: false,
            summed: 0,
            spec,
            fft_in,
            fwd_scratch: scratch,
            inv_scratch,
            fwd,
            inv,
        })
    }
    fn set_phase_stagger(&mut self, stagger: usize) {
        if self.split_fft {
            self.init_fill = stagger % self.block;
            self.reset();
        }
    }
    fn run_split_fwd_l(&mut self) {
        let n = self.slots_l.len();
        self.slot = if self.slot + 1 == n { 0 } else { self.slot + 1 };
        let nz_l = self.fwd_buf_l.iter().any(|&v| v != 0.0);
        if let Some(flag) = self.slot_nz_l.get_mut(self.slot) {
            *flag = nz_l;
        }
        if nz_l {
            self.fft_in.copy_from_slice(&self.fwd_buf_l);
            let _ = self.fwd.process_with_scratch(
                &mut self.fft_in,
                &mut self.spec,
                &mut self.fwd_scratch,
            );
            if let Some(x) = self.slots_l.get_mut(self.slot) {
                x.set(&self.spec);
            }
        }
        self.fwd_state = 1;
    }
    fn run_split_fwd_r(&mut self) {
        let nz_r = self.fwd_buf_r.iter().any(|&v| v != 0.0);
        if let Some(flag) = self.slot_nz_r.get_mut(self.slot) {
            *flag = nz_r;
        }
        if nz_r {
            self.fft_in.copy_from_slice(&self.fwd_buf_r);
            let _ = self.fwd.process_with_scratch(
                &mut self.fft_in,
                &mut self.spec,
                &mut self.fwd_scratch,
            );
            if let Some(x) = self.slots_r.get_mut(self.slot) {
                x.set(&self.spec);
            }
        }
        self.fwd_state = 0;
    }
    fn run_split_inv_l(&mut self) {
        self.sum_to(self.acc_l.stride());
        if self.acc_nz_l {
            self.acc_l.copy_to_spec(&mut self.spec);
            let _ = self.inv.process_with_scratch(
                &mut self.spec,
                &mut self.fft_in,
                &mut self.inv_scratch,
            );
            if let Some(valid) = self.fft_in.get(self.block..2 * self.block) {
                self.next_tail_l.copy_from_slice(valid);
            }
            self.acc_l.clear();
            self.acc_nz_l = false;
        } else {
            self.next_tail_l.fill(0.0);
        }
        self.inv_l_done = true;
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
            if self.split_fft {
                // Separate fwd_l (128), fwd_r (256), CMACs (256..block-128),
                // inv_l (block-128), and inv_r (block) onto disjoint 128-frame
                // blocks so at most one FFT executes per block.
                if self.fwd_state == 2 && self.fill >= CHUNK {
                    self.run_split_fwd_l();
                }
                if self.fwd_state == 1 && self.fill >= 2 * CHUNK {
                    self.run_split_fwd_r();
                }
                let inv_l_at = self.block - CHUNK;
                if self.fwd_state == 0 && !self.inv_l_done {
                    if self.fill >= inv_l_at {
                        self.run_split_inv_l();
                    } else if self.fill > 2 * CHUNK {
                        let sum_span = (self.block - 3 * CHUNK).max(CHUNK);
                        let progress = (self.fill - 2 * CHUNK).min(sum_span);
                        let raw_upto = self.acc_l.bins() * progress / sum_span;
                        let aligned_upto = ((raw_upto + 15) & !15).min(self.acc_l.stride());
                        self.sum_to(aligned_upto);
                    }
                }
                if self.fill == self.block {
                    self.fill = 0;
                    self.block_done_split();
                }
            } else {
                let raw_upto = self.acc_l.bins() * self.fill / self.block;
                let aligned_upto = ((raw_upto + 15) & !15).min(self.acc_l.stride());
                self.sum_to(aligned_upto);
                if self.fill == self.block {
                    self.fill = 0;
                    self.block_done();
                }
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
    fn block_done_split(&mut self) {
        if self.fwd_state == 2 {
            self.run_split_fwd_l();
        }
        if self.fwd_state == 1 {
            self.run_split_fwd_r();
        }
        if !self.inv_l_done {
            self.run_split_inv_l();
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
        std::mem::swap(&mut self.tail_l, &mut self.next_tail_l);
        self.inv_l_done = false;
        self.summed = 0;
        self.fwd_buf_l.copy_from_slice(&self.buf_l);
        self.fwd_buf_r.copy_from_slice(&self.buf_r);
        self.fwd_state = 2;
        self.buf_l.copy_within(self.block..2 * self.block, 0);
        self.buf_r.copy_within(self.block..2 * self.block, 0);
    }
    fn reset(&mut self) {
        self.fill = self.init_fill;
        self.slot = 0;
        self.fwd_state = 0;
        self.inv_l_done = false;
        self.acc_l.clear();
        self.acc_r.clear();
        self.acc_nz_l = false;
        self.acc_nz_r = false;
        self.summed = 0;
        self.buf_l.fill(0.0);
        self.buf_r.fill(0.0);
        self.fwd_buf_l.fill(0.0);
        self.fwd_buf_r.fill(0.0);
        self.tail_l.fill(0.0);
        self.tail_r.fill(0.0);
        self.next_tail_l.fill(0.0);
        self.slot_nz_l.fill(false);
        self.slot_nz_r.fill(false);
    }
}
struct Mono {
    head: [f32; HEAD],
    line: [f32; HEAD - 1 + CHUNK],
    stages: Vec<Stage>,
}
impl Mono {
    fn new(ir: &[f32], base_stagger: usize, planner: &mut RealFftPlanner<f32>) -> Self {
        let mut head = [0.0; HEAD];
        for (h, t) in head.iter_mut().rev().zip(ir) {
            *h = *t;
        }
        let mut from = HEAD;
        let mut stages = Vec::new();
        for (idx, (block, to)) in STAGES.into_iter().enumerate() {
            let init_fill = base_stagger + idx * CHUNK;
            stages.extend(Stage::new(ir, block, from, to, init_fill, planner));
            from = to;
        }
        Self {
            head,
            line: [0.0; HEAD - 1 + CHUNK],
            stages,
        }
    }
    fn set_phase_stagger(&mut self, base_stagger: usize) {
        for (idx, s) in self.stages.iter_mut().enumerate() {
            s.set_phase_stagger(base_stagger + idx * CHUNK);
        }
    }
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
struct DualMono {
    head: [f32; HEAD],
    line_l: [f32; HEAD - 1 + CHUNK],
    line_r: [f32; HEAD - 1 + CHUNK],
    stages: Vec<DualStage>,
}
impl DualMono {
    fn new(ir: &[f32], base_stagger: usize, planner: &mut RealFftPlanner<f32>) -> Self {
        let mut head = [0.0; HEAD];
        for (h, t) in head.iter_mut().rev().zip(ir) {
            *h = *t;
        }
        let mut from = HEAD;
        let mut stages = Vec::new();
        for (idx, (block, to)) in STAGES.into_iter().enumerate() {
            let init_fill = base_stagger + idx * CHUNK;
            stages.extend(DualStage::new(ir, block, from, to, init_fill, planner));
            from = to;
        }
        Self {
            head,
            line_l: [0.0; HEAD - 1 + CHUNK],
            line_r: [0.0; HEAD - 1 + CHUNK],
            stages,
        }
    }
    fn set_phase_stagger(&mut self, base_stagger: usize) {
        for (idx, s) in self.stages.iter_mut().enumerate() {
            s.set_phase_stagger(base_stagger + idx * CHUNK);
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
    Empty,
    Fir64(Box<DirectFir<64>>),
    Fir128(Box<DirectFir<128>>),
    Fir256(Box<DirectFir<256>>),
    Stereo { left: Box<Mono>, right: Box<Mono> },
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
/// ER/LR split crossover, independent ER/LR gains & sizes, and IR envelope
/// shaping parameters for [`Convolver::from_er_lr`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ErLrConfig {
    /// Early/late split boundary (`Auto`, `Fraction`, or `Ms`).
    pub boundary: crate::shape::ErLrBoundary,
    /// Linear gain applied to the early-reflection region (`0.0..=4.0`).
    pub er_gain: f32,
    /// Linear gain applied to the late-reverb tail (`0.0..=4.0`).
    pub lr_gain: f32,
    /// Early-reflection time-stretch factor (`0.5..=1.5`, `1.0` unchanged).
    pub er_size: f32,
    /// Late-reverb time-stretch factor (`0.5..=1.5`, `1.0` unchanged).
    pub lr_size: f32,
    /// Early-reflection `[high_pass_hz, low_pass_hz]` filter bounds.
    pub er_cuts: [f32; 2],
    /// Late-reverb `[high_pass_hz, low_pass_hz]` filter bounds.
    pub lr_cuts: [f32; 2],
    /// IR amplitude envelope (`attack_ms`, `hold_ms`, `decay_ms`, fades, knots).
    pub envelope: crate::shape::IrEnvelope,
    /// Predelay in milliseconds (`>= 0.0`).
    pub predelay_ms: f32,
    /// Reverse the impulse response before ER/LR shaping.
    pub reverse: bool,
}

impl Default for ErLrConfig {
    fn default() -> Self {
        Self {
            boundary: crate::shape::ErLrBoundary::Auto,
            er_gain: 1.0,
            lr_gain: 1.0,
            er_size: 1.0,
            lr_size: 1.0,
            er_cuts: [20.0, f32::INFINITY],
            lr_cuts: [20.0, f32::INFINITY],
            envelope: crate::shape::IrEnvelope::default(),
            predelay_ms: 0.0,
            reverse: false,
        }
    }
}

/// Applies ER/LR crossover split, independent ER/LR time-stretch, independent
/// ER/LR EQ cuts, smooth cosine-crossfaded ER/LR gain balance, IR attack/decay
/// envelope, and predelay off the audio thread.
#[must_use]
pub fn shape_er_lr_ir(
    left: &[f32],
    right: &[f32],
    rate: u32,
    cfg: &ErLrConfig,
    max_frames: usize,
) -> (Vec<f32>, Vec<f32>) {
    let mut l = left.to_vec();
    let mut r = right.to_vec();
    if cfg.reverse {
        l.reverse();
        r.reverse();
    }
    let er_size = if cfg.er_size.is_finite() {
        cfg.er_size.clamp(0.25, 4.0)
    } else {
        1.0
    };
    let lr_size = if cfg.lr_size.is_finite() {
        cfg.lr_size.clamp(0.25, 4.0)
    } else {
        1.0
    };
    let er_g = if cfg.er_gain.is_finite() {
        cfg.er_gain.clamp(0.0, 4.0)
    } else {
        1.0
    };
    let lr_g = if cfg.lr_gain.is_finite() {
        cfg.lr_gain.clamp(0.0, 4.0)
    } else {
        1.0
    };
    let needs_stretch = (er_size - 1.0).abs() > 1e-4 || (lr_size - 1.0).abs() > 1e-4;
    let needs_gain = (er_g - 1.0).abs() > 1e-5 || (lr_g - 1.0).abs() > 1e-5;
    let cut_active = |c: [f32; 2]| {
        c[0] > 20.0 || (c[1].is_finite() && c[1] > 0.0 && c[1] <= rate.max(1) as f32 * 0.45)
    };
    let needs_cut = cut_active(cfg.er_cuts) || cut_active(cfg.lr_cuts);
    let cuts_differ = cfg.er_cuts != cfg.lr_cuts;
    let mut split_frac = if needs_stretch || (needs_cut && cuts_differ) || needs_gain {
        crate::shape::resolve_boundary([&l, &r], rate, cfg.boundary)
    } else {
        0.0
    };
    if needs_stretch {
        let at = ((l.len() as f32 * split_frac).round() as usize).min(l.len());
        for c in [&mut l, &mut r] {
            let (a, b) = c.split_at(at.min(c.len()));
            let mut out = crate::shape::stretch(a, er_size);
            out.extend(crate::shape::stretch(b, lr_size));
            *c = out;
        }
        split_frac = (at as f32 * er_size / l.len().max(1) as f32).clamp(0.0, 1.0);
    }

    // Apply independent ER / LR high-pass and low-pass cuts across the crossover.
    if needs_cut {
        let crossover = cuts_differ.then_some(split_frac);
        l = crate::shape::cut_with_boundary(&l, rate, cfg.er_cuts, cfg.lr_cuts, crossover);
        r = crate::shape::cut_with_boundary(&r, rate, cfg.er_cuts, cfg.lr_cuts, crossover);
    }

    // Apply independent ER / LR gains with a smooth raised-cosine transition across the split.
    // Boundary endpoints `0` (all LR) and `len` (all ER) skip the crossfade so sample 0 or the
    // final tail is never erroneously attenuated.
    if needs_gain {
        let len = l.len().max(r.len());
        let split_idx = ((len as f32 * split_frac).round() as usize).min(len);
        if split_idx == 0 {
            for c in [&mut l, &mut r] {
                for s in c.iter_mut() {
                    *s *= lr_g;
                }
            }
        } else if split_idx >= len {
            for c in [&mut l, &mut r] {
                for s in c.iter_mut() {
                    *s *= er_g;
                }
            }
        } else {
            let xfade = ((rate.max(1) as usize) / 250).clamp(8, 256); // ~4 ms cosine crossover
            let lo = split_idx.saturating_sub(xfade / 2);
            let hi = split_idx.saturating_add(xfade / 2).min(len);
            let span = hi.saturating_sub(lo).max(1) as f32;
            for c in [&mut l, &mut r] {
                for (i, s) in c.iter_mut().enumerate() {
                    let g = if i < lo {
                        er_g
                    } else if i >= hi {
                        lr_g
                    } else {
                        let t = (i - lo) as f32 / span;
                        let w = 0.5 - 0.5 * (std::f32::consts::PI * t).cos();
                        er_g + (lr_g - er_g) * w
                    };
                    *s *= g;
                }
            }
        }
    }

    // Apply IR attack/hold/decay/fade/knot envelope.
    crate::shape::apply_envelope([&mut l, &mut r], rate, &cfg.envelope);

    // Apply predelay and clamp to `max_frames` using overflow-safe arithmetic.
    let pre_ms = if cfg.predelay_ms.is_nan() {
        0.0
    } else {
        cfg.predelay_ms.clamp(0.0, 10_000.0)
    };
    let pre =
        ((f64::from(pre_ms) * 0.001 * f64::from(rate.max(1))).round() as usize).min(max_frames);
    if pre > 0 {
        let target_l = pre.saturating_add(l.len()).min(max_frames);
        let target_r = pre.saturating_add(r.len()).min(max_frames);
        let mut pl = vec![0.0; target_l];
        let mut pr = vec![0.0; target_r];
        let copy_l = l.len().min(target_l.saturating_sub(pre));
        let copy_r = r.len().min(target_r.saturating_sub(pre));
        if let (Some(dst), Some(src)) = (pl.get_mut(pre..pre + copy_l), l.get(..copy_l)) {
            dst.copy_from_slice(src);
        }
        if let (Some(dst), Some(src)) = (pr.get_mut(pre..pre + copy_r), r.get(..copy_r)) {
            dst.copy_from_slice(src);
        }
        return (pl, pr);
    }
    l.truncate(max_frames);
    r.truncate(max_frames);
    (l, r)
}

pub struct Convolver {
    channels: Channels,
    taps: usize,
    quiet: usize,
    asleep: bool,
    srate: f32,
    srate_accum: f32,
    srate_hold: [f32; 2],
}
impl Convolver {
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
                Channels::Shared(Box::new(DualMono::new(left, 0, &mut planner)))
            } else {
                Channels::Stereo {
                    left: Box::new(Mono::new(left, 0, &mut planner)),
                    right: Box::new(Mono::new(right, CHUNK, &mut planner)),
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
    #[must_use]
    pub fn from_er_lr(
        left: &[f32],
        right: &[f32],
        rate: u32,
        cfg: &ErLrConfig,
        max_frames: usize,
    ) -> Self {
        let (l, r) = shape_er_lr_ir(left, right, rate, cfg, max_frames);
        Self::new(&l, &r)
    }
    pub fn set_srate(&mut self, srate: f32) {
        self.srate = srate.clamp(0.05, 1.0);
    }
    /// Deterministically staggers this convolver's partitioned-FFT stage phases
    /// by `index` so multiple convolvers on parallel buses never align their
    /// 2048/8192-sample FFTs on the same audio block.
    pub fn set_phase_stagger(&mut self, index: usize) {
        self.reset();
        let base = index.wrapping_mul(4 * CHUNK);
        match &mut self.channels {
            Channels::Stereo { left, right } => {
                left.set_phase_stagger(base);
                // Offset by 2 * CHUNK so right's forward FFT never lands on left's
                // inverse FFT (`base + CHUNK` collides with `t = -base`).
                right.set_phase_stagger(base + 2 * CHUNK);
            }
            Channels::Shared(dual) => dual.set_phase_stagger(base),
            Channels::Empty | Channels::Fir64(_) | Channels::Fir128(_) | Channels::Fir256(_) => {}
        }
    }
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
    #[must_use]
    pub fn taps(&self) -> usize {
        self.taps
    }
    pub fn is_silent(&self) -> bool {
        self.quiet >= self.taps
    }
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

    #[test]
    fn er_lr_split_and_ir_envelope_measurably_shape_convolved_response() {
        let rate = 48_000u32;
        let len = 4800usize; // 100 ms flat IR
        let ir = vec![0.5f32; len];

        let cfg_er_only = ErLrConfig {
            boundary: crate::shape::ErLrBoundary::Ms(30.0),
            er_gain: 1.0,
            lr_gain: 0.05,
            envelope: crate::shape::IrEnvelope {
                attack_ms: 8.0,
                hold_ms: 0.0,
                decay_ms: 0.0,
                fade_in_ms: 0.0,
                fade_out_ms: 0.0,
                knots: None,
            },
            ..ErLrConfig::default()
        };
        let cfg_lr_only = ErLrConfig {
            boundary: crate::shape::ErLrBoundary::Ms(30.0),
            er_gain: 0.05,
            lr_gain: 1.0,
            ..ErLrConfig::default()
        };
        let cfg_decay = ErLrConfig {
            boundary: crate::shape::ErLrBoundary::Ms(30.0),
            er_gain: 1.0,
            lr_gain: 1.0,
            envelope: crate::shape::IrEnvelope {
                attack_ms: 0.0,
                hold_ms: 20.0,
                decay_ms: 40.0,
                fade_in_ms: 0.0,
                fade_out_ms: 0.0,
                knots: None,
            },
            ..ErLrConfig::default()
        };

        let run_imp = |cfg: &ErLrConfig| -> Vec<[f32; 2]> {
            let mut conv = Convolver::from_er_lr(&ir, &ir, rate, cfg, 16_000);
            let mut io = vec![[0.0f32; 2]; len];
            io[0] = [1.0, 1.0];
            conv.process(&mut io);
            io
        };

        let out_er = run_imp(&cfg_er_only);
        let out_lr = run_imp(&cfg_lr_only);
        let out_decay = run_imp(&cfg_decay);

        let rms = |s: &[[f32; 2]]| -> f32 {
            (s.iter().map(|f| f[0] * f[0]).sum::<f32>() / s.len().max(1) as f32).sqrt()
        };
        // Attack envelope attenuates sample 0..96 (<2 ms) relative to 10..25 ms in ER-only mode.
        assert!(rms(&out_er[..96]) < rms(&out_er[480..1200]) * 0.35);
        // ER gain boost vs LR cut makes 10..25 ms >> 50..90 ms in ER-only mode, and vice versa in LR-only.
        let er_ratio = rms(&out_er[480..1200]) / rms(&out_er[2400..4400]).max(1e-6);
        let lr_ratio = rms(&out_lr[480..1200]) / rms(&out_lr[2400..4400]).max(1e-6);
        assert!(
            er_ratio > 8.0 && lr_ratio < 0.2,
            "expected distinct ER/LR energy balance: er_ratio={er_ratio:.2} lr_ratio={lr_ratio:.2}"
        );
        // Decay envelope strongly attenuates late tail past hold+decay (60..90 ms) vs unshaped LR.
        assert!(
            rms(&out_decay[2880..4400]) < rms(&out_lr[2880..4400]) * 0.05,
            "expected >26 dB tail decay: decay={} flat={}",
            rms(&out_decay[2880..4400]),
            rms(&out_lr[2880..4400])
        );
    }

    #[test]
    fn er_lr_boundary_endpoints_and_huge_predelay_are_safe() {
        let rate = 48_000;
        let mut ir = vec![0.0f32; 2048];
        ir[0] = 1.0;
        ir[2047] = 1.0;

        let (l0, _) = shape_er_lr_ir(
            &ir,
            &ir,
            rate,
            &ErLrConfig {
                boundary: crate::shape::ErLrBoundary::Fraction(0.0),
                er_gain: 0.0,
                lr_gain: 1.0,
                ..Default::default()
            },
            4096,
        );
        assert!(
            (l0[0] - 1.0).abs() < 1e-5,
            "Boundary 0.0 must not attenuate sample 0 impulse: l0[0]={}",
            l0[0]
        );

        let (l1, _) = shape_er_lr_ir(
            &ir,
            &ir,
            rate,
            &ErLrConfig {
                boundary: crate::shape::ErLrBoundary::Fraction(1.0),
                er_gain: 1.0,
                lr_gain: 0.0,
                ..Default::default()
            },
            4096,
        );
        assert!(
            (l1[2047] - 1.0).abs() < 1e-5,
            "Boundary 1.0 must not attenuate tail sample: l1[2047]={}",
            l1[2047]
        );

        for bad_pre in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 1e12] {
            let (lp, rp) = shape_er_lr_ir(
                &ir,
                &ir,
                rate,
                &ErLrConfig {
                    predelay_ms: bad_pre,
                    ..Default::default()
                },
                4096,
            );
            assert!(lp.len() <= 4096 && rp.len() <= 4096);
        }
    }

    #[test]
    fn split_fft_and_stagger_match_naive_across_chunk_sizes() {
        // Long enough to engage all 4 stages (128, 512, 2048, 8192) including split-FFT stages.
        let ir_len = 18_000;
        let ir_l: Vec<f32> = (0..ir_len)
            .map(|i| {
                let t = i as f32;
                let env = (-t / 4000.0).exp();
                env * (t * 0.17).sin() * 0.25
            })
            .collect();
        let ir_r: Vec<f32> = (0..ir_len)
            .map(|i| {
                let t = i as f32;
                let env = (-t / 3500.0).exp();
                env * (t * 0.23 + 0.7).cos() * 0.25
            })
            .collect();

        // Short burst input so naive reference convolution is fast and exact.
        let total = 26_000;
        let mut src = vec![[0.0f32; 2]; total];
        for (i, frame) in src.iter_mut().take(1500).enumerate() {
            let t = i as f32;
            frame[0] = (t * 0.31).sin() * 0.6;
            frame[1] = (t * 0.43 + 0.5).cos() * 0.5;
        }

        // Reference via un-staggered 128-frame blocks and direct check on first 2048 + late tail.
        let mut ref_shared = Convolver::new(&ir_l, &ir_l);
        let mut ref_shared_out = src.clone();
        for chunk in ref_shared_out.chunks_mut(128) {
            ref_shared.process(chunk);
        }

        let mut ref_stereo = Convolver::new(&ir_l, &ir_r);
        let mut ref_stereo_out = src.clone();
        for chunk in ref_stereo_out.chunks_mut(128) {
            ref_stereo.process(chunk);
        }

        // Check spot-samples against direct time-domain convolution (including late 8192-stage taps).
        for &n in &[0usize, 127, 512, 2048, 8192, 16384, 18500] {
            let mut sum_l = 0.0f64;
            let mut sum_r = 0.0f64;
            let k_max = n.min(ir_len - 1);
            for k in 0..=k_max {
                sum_l += f64::from(src[n - k][0]) * f64::from(ir_l[k]);
                sum_r += f64::from(src[n - k][1]) * f64::from(ir_r[k]);
            }
            assert!(
                (f64::from(ref_stereo_out[n][0]) - sum_l).abs() < 2e-4,
                "stereo L mismatch at {n}: got {} want {sum_l}",
                ref_stereo_out[n][0]
            );
            assert!(
                (f64::from(ref_stereo_out[n][1]) - sum_r).abs() < 2e-4,
                "stereo R mismatch at {n}: got {} want {sum_r}",
                ref_stereo_out[n][1]
            );
            assert!(
                (f64::from(ref_shared_out[n][0]) - sum_l).abs() < 2e-4,
                "shared L mismatch at {n}: got {} want {sum_l}",
                ref_shared_out[n][0]
            );
        }

        // Now verify arbitrary phase staggers and odd/large chunk sizes match bit-close to reference.
        for &(stagger, chunks) in &[
            (1usize, &[13usize, 64, 128, 7, 512, 1][..]),
            (5usize, &[64usize, 64, 128, 257][..]),
            (13usize, &[31usize, 128, 1024, 5][..]),
        ] {
            let mut conv_shared = Convolver::new(&ir_l, &ir_l);
            conv_shared.set_phase_stagger(stagger);
            let mut out_shared = src.clone();
            let mut pos = 0;
            let mut ci = 0;
            while pos < total {
                let n = chunks[ci % chunks.len()].min(total - pos);
                conv_shared.process(&mut out_shared[pos..pos + n]);
                pos += n;
                ci += 1;
            }
            let max_err_shared = out_shared
                .iter()
                .zip(&ref_shared_out)
                .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
                .fold(0.0f32, f32::max);
            assert!(
                max_err_shared < 5e-5,
                "shared stagger={stagger} max_err={max_err_shared}"
            );

            let mut conv_stereo = Convolver::new(&ir_l, &ir_r);
            conv_stereo.set_phase_stagger(stagger);
            let mut out_stereo = src.clone();
            pos = 0;
            ci = 0;
            while pos < total {
                let n = chunks[ci % chunks.len()].min(total - pos);
                conv_stereo.process(&mut out_stereo[pos..pos + n]);
                pos += n;
                ci += 1;
            }
            let max_err_stereo = out_stereo
                .iter()
                .zip(&ref_stereo_out)
                .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
                .fold(0.0f32, f32::max);
            assert!(
                max_err_stereo < 5e-5,
                "stereo stagger={stagger} max_err={max_err_stereo}"
            );
        }
    }
}
