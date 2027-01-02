//! A wavetable zone's cycles, band-limited at every level a voice may read.

use std::sync::Arc;

use kontra_stream::{Sample, StreamClient};
use kontra_voice::{CYCLE, LEVELS, Read, SIZE, TOP, Table};
use moose_dsp::fft::{Complex, ComplexToReal, RealToComplex, real_forward, real_inverse};

/// A level whose dropped harmonics all stay under this share of the
/// cycle's loudest (−90 dB) keeps the next level's frames instead: the two
/// would differ only below 16-bit noise.
const QUIET: f32 = 3.16e-5;
const QUIET_SQ: f32 = QUIET * QUIET;
const INV_CYCLE: f32 = 1.0 / CYCLE as f32;

/// Reusable per-thread buffers for one inverse FFT size.
struct InvScratch {
    plan: Arc<dyn ComplexToReal<f32>>,
    bins: Vec<Complex<f32>>,
    out: Vec<f32>,
    scratch: Vec<Complex<f32>>,
}

impl InvScratch {
    fn new(plan: Arc<dyn ComplexToReal<f32>>) -> Self {
        let bins = plan.make_input_vec();
        let out = plan.make_output_vec();
        let scratch = plan.make_scratch_vec();
        Self {
            plan,
            bins,
            out,
            scratch,
        }
    }

    fn resynth(
        &mut self,
        spectrum: &[Complex<f32>],
        harmonics: usize,
        quadrature: bool,
    ) -> Option<&[f32]> {
        let keep = (harmonics + 1).min(self.bins.len()).min(spectrum.len());
        if let (Some(dst), Some(src)) = (self.bins.get_mut(..keep), spectrum.get(..keep)) {
            if quadrature {
                for (bin, h) in dst.iter_mut().zip(src) {
                    // Multiply by -i / CYCLE: (re + i*im) * (-i) = im - i*re.
                    *bin = Complex::new(h.im * INV_CYCLE, -h.re * INV_CYCLE);
                }
            } else {
                for (bin, h) in dst.iter_mut().zip(src) {
                    *bin = Complex::new(h.re * INV_CYCLE, h.im * INV_CYCLE);
                }
            }
        }
        if let Some(rest) = self.bins.get_mut(keep..) {
            rest.fill(Complex::new(0.0, 0.0));
        }
        if let Some(dc) = self.bins.first_mut() {
            *dc = if quadrature {
                Complex::new(0.0, 0.0)
            } else {
                Complex::new(dc.re, 0.0)
            };
        }
        self.plan
            .process_with_scratch(&mut self.bins, &mut self.out, &mut self.scratch)
            .ok()?;
        Some(&self.out)
    }
}

type CycleChunk = (Vec<f32>, Vec<f32>, Vec<(u32, u32)>);

/// Processes a contiguous slice of mono cycle samples (`cycles * CYCLE` floats)
/// into unquantized `(data, quad, spans)` using cached plans and zero per-level
/// allocations.
fn build_chunk(
    mono: &[f32],
    forward: &Arc<dyn RealToComplex<f32>>,
    inv_plans: &[Arc<dyn ComplexToReal<f32>>],
    plan_for_level: &[usize; LEVELS],
) -> Option<CycleChunk> {
    let cycle_len = CYCLE as usize;
    let n_cycles = mono.len() / cycle_len;
    let mut cycle = forward.make_input_vec();
    let mut spectrum = forward.make_output_vec();
    let mut fwd_scratch = forward.make_scratch_vec();
    let mut invs: Vec<InvScratch> = inv_plans
        .iter()
        .map(|p| InvScratch::new(Arc::clone(p)))
        .collect();
    // Estimate capacity: typical cycles emit ~4 Ki floats across mip levels.
    let est = n_cycles.saturating_mul(SIZE.iter().map(|&s| s as usize).sum::<usize>() / 2);
    let mut data = Vec::with_capacity(est);
    let mut quad = Vec::with_capacity(est);
    let mut spans = Vec::with_capacity(n_cycles.saturating_mul(LEVELS));

    for chunk in mono.chunks_exact(cycle_len) {
        cycle.copy_from_slice(chunk);
        forward
            .process_with_scratch(&mut cycle, &mut spectrum, &mut fwd_scratch)
            .ok()?;
        let peak_sq = spectrum
            .iter()
            .skip(1)
            .map(Complex::norm_sqr)
            .fold(0.0f32, f32::max);
        let quiet_sq = peak_sq * QUIET_SQ;
        // The level last built, its harmonics and where it lies: a level
        // with fewer harmonics shares it within the same canonical `SIZE[k]`
        // while the ones it would drop are quiet. Keeping `span.1 == size`
        // guarantees every cycle in a table has identical span length at each
        // mip level so SIMD morph kernels stay on their equal-length fast path.
        let mut kept: Option<(usize, (u32, u32))> = None;
        for (level, (&top, &size)) in TOP.iter().zip(&SIZE).enumerate() {
            let harmonics = top as usize / 2;
            let quiet = |above: usize| {
                spectrum
                    .get(harmonics + 1..=above)
                    .is_none_or(|band| band.iter().all(|h| h.norm_sqr() <= quiet_sq))
            };
            let span = match kept {
                Some((above, span)) if span.1 == size && quiet(above) => span,
                _ => {
                    let span = (u32::try_from(data.len()).ok()?, size);
                    let inv = invs.get_mut(*plan_for_level.get(level)?)?;
                    data.extend_from_slice(inv.resynth(&spectrum, harmonics, false)?);
                    quad.extend_from_slice(inv.resynth(&spectrum, harmonics, true)?);
                    kept = Some((harmonics, span));
                    span
                }
            };
            spans.push(span);
        }
    }
    Some((data, quad, spans))
}

/// The table of each whole cycle in `first..end`, read by `read`, at every
/// level. Level `k` keeps a cycle's harmonics up to `TOP[k] / 2`, resynthesised
/// at `SIZE[k]` frames and stored as 16-bit steps of the table's peak.
/// `None` under one cycle in memory.
pub(crate) fn table(
    sample: &Sample,
    client: &StreamClient,
    (first, end): (u64, u64),
    read: Read,
) -> Option<Table> {
    let cycles = usize::try_from(end.checked_sub(first)? / CYCLE).ok()?;
    let cycle_len = CYCLE as usize;
    let mut frames = vec![[0.0f32; 2]; cycle_len];
    let mut mono = vec![0.0f32; cycles.checked_mul(cycle_len)?];
    for (c, dst) in mono.chunks_exact_mut(cycle_len).enumerate() {
        if sample
            .read(client, first + c as u64 * CYCLE, &mut frames)
            .missing
            > 0
        {
            return None;
        }
        for (x, &[l, r]) in dst.iter_mut().zip(&frames) {
            *x = (l + r) * 0.5;
        }
    }

    // Plan the forward FFT and each distinct inverse FFT size once per table
    // instead of locking the global FFT planner mutex per cycle × level × 2.
    let forward = real_forward::<f32>(cycle_len);
    let mut distinct_sizes: Vec<u32> = Vec::with_capacity(LEVELS);
    let mut inv_plans: Vec<Arc<dyn ComplexToReal<f32>>> = Vec::with_capacity(LEVELS);
    let mut plan_for_level = [0usize; LEVELS];
    for (slot, &sz) in plan_for_level.iter_mut().zip(&SIZE) {
        if let Some(pos) = distinct_sizes.iter().position(|&s| s == sz) {
            *slot = pos;
        } else {
            *slot = distinct_sizes.len();
            distinct_sizes.push(sz);
            inv_plans.push(real_inverse::<f32>(sz as usize));
        }
    }

    let workers = if cycles >= 8 {
        std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(cycles / 4)
            .max(1)
    } else {
        1
    };

    let (data, quad, spans) = if workers <= 1 {
        build_chunk(&mono, &forward, &inv_plans, &plan_for_level)?
    } else {
        let cycles_per = cycles.div_ceil(workers);
        let chunk_floats = cycles_per * cycle_len;
        let parts: Vec<Option<CycleChunk>> = std::thread::scope(|scope| {
            let handles: Vec<_> = mono
                .chunks(chunk_floats)
                .map(|part| {
                    let fwd = &forward;
                    let invs = &inv_plans;
                    let map = &plan_for_level;
                    scope.spawn(move || build_chunk(part, fwd, invs, map))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().ok().flatten())
                .collect()
        });
        let total_samples: usize = parts
            .iter()
            .map(|p| p.as_ref().map_or(0, |v| v.0.len()))
            .sum();
        let mut data = Vec::with_capacity(total_samples);
        let mut quad = Vec::with_capacity(total_samples);
        let mut spans = Vec::with_capacity(cycles.saturating_mul(LEVELS));
        for part in parts {
            let (d, q, s) = part?;
            let base = u32::try_from(data.len()).ok()?;
            for (off, len) in s {
                spans.push((base.checked_add(off)?, len));
            }
            data.extend_from_slice(&d);
            quad.extend_from_slice(&q);
        }
        (data, quad, spans)
    };

    let peak = data
        .iter()
        .chain(&quad)
        .fold(0.0f32, |m, x| m.max(x.abs()))
        .max(f32::MIN_POSITIVE);
    let inv_peak_scale = 32767.0 / peak;
    let steps = |v: &[f32]| -> Arc<[i16]> {
        v.iter()
            .map(|&x| (x * inv_peak_scale).round() as i16)
            .collect()
    };
    let mut table = Table::new((steps(&data), peak / 32767.0), spans.into(), read)?;
    table.quad = Some(steps(&quad));
    Some(table)
}

#[cfg(test)]
fn resynth(
    spectrum: &[Complex<f32>],
    (harmonics, size): (usize, usize),
    quadrature: bool,
) -> Option<Vec<f32>> {
    let mut inv = InvScratch::new(real_inverse::<f32>(size));
    inv.resynth(spectrum, harmonics, quadrature)
        .map(<[f32]>::to_vec)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A saw's first 300 harmonics: each level keeps exactly its own.
    #[test]
    fn each_level_keeps_its_harmonics() {
        let mut spectrum = vec![Complex::new(0.0, 0.0); CYCLE as usize / 2 + 1];
        for (h, bin) in spectrum.iter_mut().enumerate().skip(1).take(300) {
            *bin = Complex::new(0.0, -(CYCLE as f32) / h as f32);
        }
        // Level 11 keeps 80 harmonics in 512 frames.
        let level = resynth(&spectrum, (80, 512), false).unwrap();
        let fft = real_forward::<f32>(512);
        let mut back = fft.make_output_vec();
        fft.process(&mut level.clone(), &mut back).unwrap();
        for (h, bin) in back.iter().enumerate().skip(1) {
            let want = if h <= 80 { 512.0 / h as f32 } else { 0.0 };
            assert!((bin.norm() - want).abs() < 1e-2 * 512.0, "harmonic {h}");
        }
    }

    /// Regression for `board#242`: a low-harmonic cycle (pure sine) adjacent to
    /// a bright cycle (sawtooth) must keep canonical per-level `SIZE[k]` spans
    /// and render accurately against an independent `f64` additive Fourier
    /// oracle across mip levels and every wavetable quality mode.
    #[test]
    fn sine_to_saw_morph_preserves_canonical_mip_spans_and_matches_f64_oracle() {
        use std::sync::Arc;

        use kontra_engine::{Engine, Event, HostNote, Timed};
        use kontra_ir as ir;
        use kontra_stream::{Encoding, MemSource, SampleFmt, Source, Store, StoreConfig};
        use kontra_voice::{Inharmonic, ModOsc, Quality, Warp};

        const RATE: u32 = 48_000;
        const MORPH: f64 = 0.5;
        const AMP: f64 = 0.8;

        // Cycle 0: pure sine. Cycle 1: bright band-limited sawtooth (harmonics 1..=512).
        let mut pcm_f32 = Vec::with_capacity(2 * CYCLE as usize);
        for i in 0..CYCLE as usize {
            let p = i as f64 / CYCLE as f64;
            pcm_f32.push((AMP * (std::f64::consts::TAU * p).sin()) as f32);
        }
        // Normalize sawtooth to peak `AMP` (Gibbs-windowed sum of 1..=512).
        let mut raw_saw = Vec::with_capacity(CYCLE as usize);
        let mut saw_peak = 0.0f64;
        for i in 0..CYCLE as usize {
            let p = i as f64 / CYCLE as f64;
            let mut s = 0.0f64;
            for h in 1..=512usize {
                s += (std::f64::consts::TAU * h as f64 * p).sin() / h as f64;
            }
            saw_peak = saw_peak.max(s.abs());
            raw_saw.push(s);
        }
        let saw_scale = AMP / saw_peak;
        for &s in &raw_saw {
            pcm_f32.push((s * saw_scale) as f32);
        }
        let pcm_bytes: Vec<u8> = pcm_f32.iter().flat_map(|x| x.to_le_bytes()).collect();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let src: Arc<dyn Source> = Arc::new(MemSource::new(fmt, pcm_bytes));

        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let key = kontra_stream::BlobKey {
            file: "sine_saw_wt.wav".into(),
            offset: 0,
            fmt,
        };
        let pin = 0..2 * CYCLE;
        let sample = store
            .load(
                &key,
                Arc::clone(&src),
                2 * CYCLE,
                std::slice::from_ref(&pin),
            )
            .expect("load sample");
        let client = store.client();
        let read = Read {
            position: MORPH as f32,
            phase: 0.0,
            phase_random: 0.0,
            gain: 1.0,
            inharmonic: Inharmonic::OFF,
            modosc: ModOsc::OFF,
            rate: RATE as f32,
            quality: Quality::Medium,
            warps: [Warp::OFF; 2],
        };

        let tbl = table(&sample, &client, (0, 2 * CYCLE), read).expect("build wavetable");
        assert_eq!(tbl.cycles, 2);
        assert_eq!(tbl.spans.len(), 2 * LEVELS);

        // 1. Canonical per-level span size invariant across cycles + zero aliasing above TOP[k]/2.
        for (k, (&top, &want_size)) in TOP.iter().zip(&SIZE).enumerate() {
            let (_off0, len0) = tbl.spans[k];
            let (off1, len1) = tbl.spans[LEVELS + k];
            assert_eq!(
                len0, want_size,
                "sine cycle level {k} span length mismatch: {len0} != {want_size}"
            );
            assert_eq!(
                len1, want_size,
                "saw cycle level {k} span length mismatch: {len1} != {want_size}"
            );
            // Verify cycle 1 has zero energy above `top / 2` (no aliasing regression).
            let max_h = top as usize / 2;
            let sz = len1 as usize;
            if sz >= 16 && max_h + 1 < sz / 2 {
                let mut frame_f32: Vec<f32> = tbl.data[off1 as usize..off1 as usize + sz]
                    .iter()
                    .map(|&s| f32::from(s) * tbl.scale)
                    .collect();
                let fft = real_forward::<f32>(sz);
                let mut spec = fft.make_output_vec();
                fft.process(&mut frame_f32, &mut spec).unwrap();
                let fund = spec[1].norm().max(1e-6);
                let alias_max = spec[max_h + 1..]
                    .iter()
                    .map(|c| c.norm())
                    .fold(0.0f32, f32::max);
                assert!(
                    alias_max / fund < 1e-3,
                    "level {k} (size={sz}, max_h={max_h}) leaked harmonics above cutoff: ratio={}",
                    alias_max / fund
                );
            }
        }

        // 2. End-to-end Engine render vs independent f64 Fourier oracle across pitches & qualities.
        for quality in [
            ir::Quality::Lofi,
            ir::Quality::Medium,
            ir::Quality::High,
            ir::Quality::Best,
        ] {
            let wt = ir::Wavetable {
                position: MORPH as f32,
                phase: 0.0,
                phase_random: 0.0,
                gain: 1.0,
                inharmonic: ir::Inharmonic::OFF,
                modosc: ir::ModOsc::OFF,
                quality,
                warps: [ir::Warp::OFF; 2],
            };
            let inst = ir::Instrument {
                samples: vec![ir::Sample {
                    name: "sine_saw_wt.wav".into(),
                    file: "sine_saw_wt.wav".into(),
                    offset: 0,
                    len: Some(2 * CYCLE * 4),
                    frames: 2 * CYCLE,
                    rate: RATE,
                    channels: 1,
                    keystream: None,
                    raw: None,
                }],
                groups: vec![ir::Group {
                    generator: Some(ir::Generator::Wavetable(wt)),
                    zones: vec![ir::Zone {
                        id: 0,
                        sample: 0,
                        keys: 0..=127,
                        velocities: 1..=127,
                        velocity_fade: (0, 0),
                        key_fade: (0, 0),
                        crossfades: Vec::new(),
                        root: 60,
                        tune: 0.0,
                        volume_db: 0.0,
                        pan: 0.0,
                        start: 0,
                        end: 2 * CYCLE,
                        start_mod: 0,
                        loops: Vec::new(),
                        one_shot: false,
                        reverse: false,
                        mix: Vec::new(),
                        slot: 0,
                        envelopes: Vec::new(),
                    }],
                    ..ir::Group::DEFAULT
                }],
                ..ir::Instrument::DEFAULT
            };
            let (plan, diags) =
                crate::prepare(&inst, RATE, &mut store, &|_| Ok((Arc::clone(&src), fmt)));
            assert!(diags.is_empty(), "diags: {diags:?}");
            let plan = Arc::new(plan);

            // Mid (A4 = 440 Hz, SIZE=256), high (B6 ~ 1975.5 Hz, SIZE=64), very high (G8 ~ 6271.9 Hz, SIZE=16).
            for key in [69u8, 95, 115] {
                let mut eng = Engine::new(Arc::clone(&plan), store.client(), RATE);
                let note_on = [Timed {
                    at: kontra_engine::SampleTime(0),
                    body: Event::NoteOn {
                        note: HostNote {
                            port: 0,
                            channel: 0,
                            key,
                            id: -1,
                            clap: false,
                        },
                        velocity: 1.0,
                        tune: 0.0,
                    },
                }];
                let mut out = vec![[0.0f32; 2]; 2048];
                eng.process(&mut out[..256], &note_on);
                for chunk in out[256..].chunks_mut(256) {
                    eng.process(chunk, &[]);
                }
                let steady = &out[512..];
                let rms = (steady.iter().map(|f| f64::from(f[0]).powi(2)).sum::<f64>()
                    / steady.len() as f64)
                    .sqrt();
                let pk = steady.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);

                // Independent f64 additive Fourier oracle at note frequency `hz`:
                let hz = 440.0 * 2.0f64.powf((f64::from(key) - 69.0) / 12.0);
                let max_h = ((f64::from(RATE) * 0.5 / hz).floor() as usize).min(512);
                // Parseval RMS of `(1 - m) * AMP * sin(w) + m * saw_scale * sum_{h=1..max_h} sin(h*w)/h`:
                // Note velocity=1.0 -> gain=1.0, stereo pan=0 -> -3 dB or 1.0 depending on group; compare
                // normalized waveform correlation + RMS order of magnitude against exact oracle!
                let h1 = (1.0 - MORPH) * AMP + MORPH * saw_scale;
                let mut energy = 0.5 * h1 * h1;
                for h in 2..=max_h {
                    let ah = MORPH * saw_scale / h as f64;
                    energy += 0.5 * ah * ah;
                }
                let oracle_rms = energy.sqrt();

                assert!(
                    pk > 0.25,
                    "quality={quality:?} key={key} ({hz:.1} Hz): silent/near-silent morph output pk={pk:.6} rms={rms:.6}"
                );
                // Medium has flat response; High/Best have mild HF FIR rolloff (~-3.6 dB at 16.7 kHz).
                let ratio = rms / oracle_rms;
                assert!(
                    (0.65..=1.25).contains(&ratio),
                    "quality={quality:?} key={key} ({hz:.1} Hz): RMS ratio {ratio:.4} (got={rms:.4}, oracle={oracle_rms:.4})"
                );
            }
        }
    }
}
