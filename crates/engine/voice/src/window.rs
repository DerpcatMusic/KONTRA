//! Source window decoding, span calculation, pitch ramp, and interpolation.

use kontra_stream::{Mix, StreamClient};

use crate::resample::{
    BANK_PHASES, ExactRow, SincBank, hermite_stereo, sinc_half_for, sinc_params,
};
use crate::zone::{Loop, Region};
use crate::{SCRATCH, Scratch};

/// Resampling law for ordinary sample voices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleInterpolation {
    /// Hermite at or below unity, band-limited sinc above it.
    Native,
    Linear,
    /// Four-point cubic in both pitch directions, without a low-pass filter.
    Lagrange,
}

/// Which pre-decoded window buffer holds the source frames for the current chunk.
#[derive(Clone, Copy)]
pub(crate) enum WindowBuf {
    Ahead(usize),
    Scratch,
}

/// A step that rises by `per_frame` each output frame for `frames` frames
/// from the anchor, then holds: a glide's piece between two control steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Ramp {
    pub(crate) per_frame: f64,
    pub(crate) frames: u64,
}

impl Ramp {
    pub(crate) const NONE: Self = Self {
        per_frame: 0.0,
        frames: 0,
    };

    /// The step of output frame `k` after the anchor.
    #[inline]
    pub(crate) fn step_at(self, step: f64, k: u64) -> f64 {
        step + self.per_frame * k.min(self.frames) as f64
    }

    /// Source frames the first `k` output frames after the anchor cover:
    /// the sum of their steps, in closed form.
    #[inline]
    pub(crate) fn travel(self, step: f64, k: u64) -> f64 {
        let r = k.min(self.frames) as f64;
        let held = k.saturating_sub(self.frames) as f64;
        step * k as f64 + self.per_frame * (r * (r - 1.0) / 2.0 + held * self.frames as f64)
    }

    /// The largest step it reaches.
    #[inline]
    pub(crate) fn peak(self, step: f64) -> f64 {
        step.max(self.step_at(step, self.frames))
    }
}

/// Single-run forward offset when `lo >= 0` stays inside a non-crossfaded 0/1-loop region.
#[inline(always)]
pub(crate) fn simple_forward_pos(
    region: &Region,
    loops: &[Loop],
    lo: i64,
    len: usize,
    released: Option<u64>,
) -> Option<u64> {
    if region.reverse || lo < 0 {
        return None;
    }
    let (pos, n) = (lo as u64, len as u64);
    let p = region.start.saturating_add(pos);
    if loops.is_empty() {
        return (p.saturating_add(n) <= region.end).then_some(p);
    }
    let [l] = loops else { return None };
    if l.alternating
        || l.count != 0
        || (l.until_release && released.is_some())
        || l.start >= l.end
        || l.start < region.start
        || l.end > region.end
    {
        return None;
    }
    let safe_end = l.end - l.crossfade.min(l.end - l.start).min(l.start);
    let mapped = if p < l.end {
        p
    } else {
        l.start + (p - l.start) % (l.end - l.start)
    };
    (mapped.saturating_add(n) <= safe_end).then_some(mapped)
}

/// Fills `window` with the source frames from unrolled position `lo` on:
/// each run of the loops read (reversed when it plays backwards), its
/// crossfade blended in, silence where no run reaches. Returns the frames
/// that were not in memory.
pub(crate) fn fill_window(
    region: &Region,
    client: &StreamClient,
    (loops, released, mix): (&[Loop], Option<u64>, Option<&Mix>),
    lo: i64,
    partner: &mut [[f32; 2]],
    (main, blend_cache): (
        &mut kontra_stream::Decoded,
        &mut Box<kontra_stream::Decoded>,
    ),
    window: &mut [[f32; 2]],
) -> u32 {
    let sample = &region.sample;
    if let Some(sp) = simple_forward_pos(region, loops, lo, window.len(), released) {
        return sample
            .read_cached(client, sp, window, mix, Some(main))
            .missing;
    }
    let mut missing = 0;
    // Runs tile the window from the first one's offset; each read writes
    // all its frames, so only what no run covers needs zeroing.
    let (mut first, mut end) = (window.len(), 0);
    region.runs_with(loops, lo, window.len(), released, |offset, run| {
        let count = run.count;
        first = first.min(offset);
        end = end.max(offset + count);
        let Some(dst) = window.get_mut(offset..offset + count) else {
            return;
        };
        let low = if run.descending {
            run.first + 1 - count as u64
        } else {
            run.first
        };
        missing += sample
            .read_cached(client, low, dst, mix, Some(main))
            .missing;
        if run.descending {
            dst.reverse();
        }
        if let Some(xf) = run.crossfade()
            && let (Some(blend), Some(head)) = (
                partner.get_mut(..xf.count),
                dst.get_mut(xf.offset..xf.offset + xf.count),
            )
        {
            missing += sample
                .read_cached(client, xf.partner_low, blend, mix, Some(&mut **blend_cache))
                .missing;
            if xf.descending {
                blend.reverse();
            }
            for (k, (d, b)) in head.iter_mut().zip(blend.iter()).enumerate() {
                let w = (xf.progress + k as u64) as f32 / xf.len as f32;
                d[0] += (b[0] - d[0]) * w;
                d[1] += (b[1] - d[1]) * w;
            }
        }
    });
    if first >= end {
        window.fill([0.0; 2]);
    } else {
        window.get_mut(..first).unwrap_or_default().fill([0.0; 2]);
        window.get_mut(end..).unwrap_or_default().fill([0.0; 2]);
    }
    missing
}

/// The window read for `n` frames: its first source frame and its length,
/// with the interpolator's margin on both sides (including up to 3 trailing
/// padding frames for 8-wide SIMD `SincBank` rows). One frame more on each
/// side: the interpolator sums a position in another order, so one that lands
/// on a whole frame may round to the frame beside it.
#[inline]
pub(crate) fn window_span_with_bank(
    n: usize,
    (base, frames, first_step): (f64, u64, f64),
    ramp: Ramp,
    bank: Option<&'static SincBank>,
    interp: SampleInterpolation,
) -> (i64, usize) {
    let (p0, p_last, peak) = if ramp.per_frame == 0.0 {
        let start = base + first_step * frames as f64;
        (start, start + first_step * (n - 1) as f64, first_step)
    } else {
        (
            base + ramp.travel(first_step, frames),
            base + ramp.travel(first_step, frames + (n as u64 - 1)),
            ramp.peak(first_step),
        )
    };
    let (left_pad, right_pad) = if interp == SampleInterpolation::Linear {
        (1, 3)
    } else if interp == SampleInterpolation::Native && peak > 1.0 {
        let h = bank.map_or_else(|| sinc_half_for(peak), |b| b.half) as i64 + 1;
        (h + 1, h + 5)
    } else {
        (2, 4)
    };
    let lo = p0.floor() as i64 - left_pad;
    let span = (p_last.floor() as i64 + right_pad - lo) as usize;
    (lo, span)
}

/// Whether the interpolator has every frame it needs at window position `x`.
#[inline]
pub(crate) fn reads(window: usize, x: f64, step: f64, interp: SampleInterpolation) -> bool {
    if interp == SampleInterpolation::Linear {
        return x.is_finite() && x >= 0.0 && (x.floor() as usize) + 2 <= window;
    }
    if !x.is_finite() || x < 1.0 {
        return false;
    }
    if interp == SampleInterpolation::Native && step > 1.0 {
        if let Some(bank) = SincBank::of(step) {
            usize::try_from(x.round() as isize)
                .is_ok_and(|c| c >= bank.half && c - bank.half + bank.padded_frames <= window)
        } else {
            let half = sinc_half_for(step);
            usize::try_from(x.round() as isize).is_ok_and(|c| c >= half && c + half < window)
        }
    } else {
        x.floor() as usize + 3 <= window
    }
}

/// How many of `n` frames interpolation fills at this cursor, without reading
/// the source.
pub(crate) fn window_frames(
    scratch: &Scratch,
    n: usize,
    cursor: (f64, u64, f64),
    ramp: Ramp,
    interp: SampleInterpolation,
) -> usize {
    let (base, frames, first_step) = cursor;
    let (lo, span) = window_span_with_bank(n, cursor, ramp, None, interp);
    let Some(window) = scratch.window.get(..span.min(SCRATCH)).map(<[_]>::len) else {
        return 0;
    };
    (0..n.min(scratch.raw.len()) as u64)
        .take_while(|&i| {
            let x = base + ramp.travel(first_step, frames + i) - lo as f64;
            reads(window, x, ramp.step_at(first_step, frames + i), interp)
        })
        .count()
}

/// Interpolates `n` frames from `window` (starting at unrolled position `lo`)
/// into `raw` along the cursor `(base, frames, first_step)` and `ramp`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn interpolate_window(
    window: &[[f32; 2]],
    raw_buf: &mut [[f32; 2]],
    lo: i64,
    n: usize,
    (base, frames, first_step): (f64, u64, f64),
    ramp: Ramp,
    cached_bank: Option<&'static SincBank>,
    rows: &mut [ExactRow],
    interp: SampleInterpolation,
) -> usize {
    // Integer unity playback is a direct copy for all three laws.
    let n = n.min(raw_buf.len());
    let raw = raw_buf.split_at_mut(n).0;
    if n == 0 {
        return 0;
    }
    if ramp.per_frame == 0.0
        && first_step == 1.0
        && base.fract() == 0.0
        && let Ok(start) = usize::try_from(base as i64 + frames as i64 - lo)
        && start >= 1
        && start + n + 2 <= window.len()
        && let Some(src) = window.get(start..start + n)
    {
        raw.copy_from_slice(src);
        return n;
    }
    if interp == SampleInterpolation::Lagrange {
        return kontra_dsp_core::simd::wavetable::lagrange_stereo_fast(
            window,
            raw,
            base,
            lo,
            frames,
            first_step,
            (ramp.per_frame, ramp.frames),
        );
    }
    if ramp.per_frame == 0.0 {
        if interp == SampleInterpolation::Linear {
            return kontra_stream::Sample::resample_linear_const_stereo(
                window, raw, base, lo, frames, first_step,
            );
        }
        let base_rel = base + first_step * frames as f64 - lo as f64;
        let end_rel = base_rel + first_step * (n - 1) as f64;
        if first_step <= 1.0 {
            if base_rel >= 1.0 && end_rel.is_finite() {
                let b_last = end_rel.floor() as usize;
                if b_last + 3 <= window.len() {
                    return kontra_dsp_core::simd::wavetable::hermite_const_stereo_fast(
                        window, raw, base, lo, frames, first_step,
                    );
                }
            }
        } else if let Some(bank) = cached_bank.or_else(|| SincBank::of(first_step))
            && base_rel >= 1.0
            && end_rel.is_finite()
            && let (Ok(c0), Ok(c_last)) = (
                usize::try_from(base_rel.round() as isize),
                usize::try_from(end_rel.round() as isize),
            )
            && c0 >= bank.half
            && c_last >= bank.half
            && c_last - bank.half + bank.padded_frames <= window.len()
        {
            return kontra_dsp_core::simd::wavetable::sinc_const_stereo_fast(
                window,
                raw,
                &bank.rows,
                BANK_PHASES,
                bank.chunks_per_row,
                bank.half,
                bank.padded_frames,
                base,
                lo,
                frames,
                first_step,
            );
        }
    }
    if interp == SampleInterpolation::Linear {
        return kontra_stream::Sample::resample_linear_ramp_stereo(
            window,
            raw_buf,
            (lo, n, base, frames),
            (first_step, ramp.per_frame, ramp.frames),
        );
    }
    let at = |i: u64| base + ramp.travel(first_step, frames + i);
    let mut exact_kernel = (f64::NAN, (0usize, 0.0f64));
    let mut filled = 0;
    let limit = n.min(raw_buf.len());
    let base_minus_lo = base - lo as f64;
    while filled < limit {
        let i = filled;
        let k0 = frames + i as u64;
        let cur_step = ramp.step_at(first_step, k0);
        let x = at(i as u64) - lo as f64;
        if !x.is_finite() || x < 1.0 {
            break;
        }
        if cur_step > 1.0 {
            if let Some(bank) = SincBank::of(cur_step) {
                let mut run = limit - i;
                if ramp.per_frame != 0.0 && k0 < ramp.frames {
                    let max_k = if ramp.per_frame > 0.0 {
                        ((bank.max_step - first_step) / ramp.per_frame).floor()
                    } else {
                        ((bank.min_step - first_step) / ramp.per_frame).ceil() - 1.0
                    };
                    run = if max_k >= k0 as f64 {
                        run.min((max_k as u64 - k0 + 1) as usize)
                    } else {
                        1
                    };
                }
                let Some(dst) = raw_buf.get_mut(i..i + run) else {
                    break;
                };
                let got = kontra_dsp_core::simd::wavetable::sinc_ramped_bank_stereo_fast(
                    window,
                    dst,
                    &bank.rows,
                    BANK_PHASES,
                    bank.chunks_per_row,
                    bank.half,
                    bank.padded_frames,
                    base_minus_lo,
                    first_step,
                    ramp.per_frame,
                    ramp.frames,
                    k0,
                );
                filled += got;
                if got < run {
                    break;
                }
                continue;
            }
            let center_i = x.round() as isize;
            let frac = x - center_i as f64;
            let Ok(center) = usize::try_from(center_i) else {
                break;
            };
            if exact_kernel.0 != cur_step {
                exact_kernel = (cur_step, sinc_params(cur_step));
            }
            let (half, scale) = exact_kernel.1;
            let Some(taps) = center
                .checked_sub(half)
                .and_then(|from| window.get(from..=center + half))
            else {
                break;
            };
            let Some(value) = ExactRow::filter(rows, taps, scale, frac as f32) else {
                break;
            };
            if let Some(frame) = raw_buf.get_mut(i) {
                *frame = value;
            }
        } else {
            // Maximal contiguous sub-run with `step <= 1.0` -> AVX-512 / AVX2 ramped Hermite.
            let remain = limit - i;
            let mut run = remain;
            if ramp.per_frame > 0.0
                && k0 < ramp.frames
                && ramp.step_at(first_step, ramp.frames) > 1.0
            {
                let max_k = ((1.0 - first_step) / ramp.per_frame).floor();
                if max_k >= k0 as f64 {
                    run = run.min((max_k as u64 - k0 + 1) as usize);
                } else {
                    run = 1;
                }
            }
            let Some(dst) = raw_buf.get_mut(i..i + run) else {
                break;
            };
            if run == 1 {
                let b = x.floor() as usize;
                let t = (x - b as f64) as f32;
                let Some(&[y0, y1, y2, y3]) = b.checked_sub(1).and_then(|s| window.get(s..b + 3))
                else {
                    break;
                };
                if let Some(frame) = dst.first_mut() {
                    *frame = hermite_stereo(y0, y1, y2, y3, t);
                }
                filled += 1;
                continue;
            }
            let got = kontra_dsp_core::simd::wavetable::hermite_ramped_stereo_fast(
                window,
                dst,
                base_minus_lo,
                first_step,
                ramp.per_frame,
                ramp.frames,
                k0,
            );
            filled += got;
            if got < run {
                break;
            }
            continue;
        }
        filled += 1;
    }
    filled
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window asked for always holds every frame read from it, also where
    /// the position lands on a whole source frame and rounds either way.
    #[test]
    fn a_window_holds_every_frame_it_was_read_for() {
        let mut rows = ExactRow::allocate();
        let mut raw = vec![[0.0; 2]; 64];
        let mut short = Vec::new();
        let glide = |frames| Ramp {
            per_frame: 1e-6,
            frames,
        };
        for key in -24..=24 {
            let step = 44_100.0 / 48_000.0 * 2f64.powf(f64::from(key) / 12.0);
            for ramp in [Ramp::NONE, glide(64), glide(100_000)] {
                for (base, first, n) in [(0.0, 0, 64), (0.0, 1, 64), (0.0, 33, 64), (7.0, 1, 17)] {
                    for chunk in 0..4_000 {
                        let cursor = (base, first + chunk * n as u64, step);
                        for interp in [
                            SampleInterpolation::Native,
                            SampleInterpolation::Linear,
                            SampleInterpolation::Lagrange,
                        ] {
                            let (lo, span) = window_span_with_bank(n, cursor, ramp, None, interp);
                            let window = vec![[0.5; 2]; span];
                            let got = interpolate_window(
                                &window, &mut raw, lo, n, cursor, ramp, None, &mut rows, interp,
                            );
                            if got != n {
                                short.push((key, ramp.frames, cursor, interp, n, got));
                            }
                        }
                    }
                }
            }
        }
        assert!(
            short.is_empty(),
            "{} short, first {:?}",
            short.len(),
            short.first()
        );
    }
}
