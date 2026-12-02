//! Source window decoding, span calculation, pitch ramp, and interpolation.

use kontra_stream::{Mix, StreamClient};

use crate::resample::{
    BANK_PHASES, SINC_LOBES, SINC_TABLE, SINC_TABLE_LEN, SincBank, hermite_stereo, sinc_at,
    sinc_half_for, sinc_params,
};
use crate::zone::{Loops, Region};
use crate::{SCRATCH, Scratch};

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

/// Fills `window` with the source frames from unrolled position `lo` on:
/// each run of the loops read (reversed when it plays backwards), its
/// crossfade blended in, silence where no run reaches. Returns the frames
/// that were not in memory.
pub(crate) fn fill_window(
    region: &Region,
    client: &StreamClient,
    (loops, released, mix): (&Loops, Option<u64>, Option<&Mix>),
    lo: i64,
    partner: &mut [[f32; 2]],
    [main, blend_cache]: &mut [Box<kontra_stream::Decoded>; 2],
    window: &mut [[f32; 2]],
) -> u32 {
    let sample = &region.sample;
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
                .read_cached(client, xf.partner_low, blend, mix, Some(blend_cache))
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
/// padding frames for 8-wide SIMD `SincBank` rows).
#[inline]
pub(crate) fn window_span_with_bank(
    n: usize,
    (base, frames, first_step): (f64, u64, f64),
    ramp: Ramp,
    bank: Option<&'static SincBank>,
) -> (i64, usize) {
    let (p0, p_last) = if ramp.per_frame == 0.0 {
        let start = base + first_step * frames as f64;
        (start, start + first_step * (n - 1) as f64)
    } else {
        (
            base + ramp.travel(first_step, frames),
            base + ramp.travel(first_step, frames + (n as u64 - 1)),
        )
    };
    let peak = if ramp.per_frame == 0.0 {
        first_step
    } else {
        ramp.peak(first_step)
    };
    let (left_pad, right_pad) = if peak > 1.0 {
        let h = bank.map_or_else(|| sinc_half_for(peak), |b| b.half) as i64 + 1;
        (h, h + 4)
    } else {
        (1, 3)
    };
    let lo = p0.floor() as i64 - left_pad;
    let span = (p_last.floor() as i64 + right_pad - lo) as usize;
    (lo, span)
}

#[inline]
pub(crate) fn window_span(n: usize, cursor: (f64, u64, f64), ramp: Ramp) -> (i64, usize) {
    window_span_with_bank(n, cursor, ramp, None)
}

/// Whether the interpolator has every frame it needs at window position `x`.
#[inline]
pub(crate) fn reads(window: usize, x: f64, step: f64) -> bool {
    if !x.is_finite() || x < 1.0 {
        return false;
    }
    if step > 1.0 {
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
) -> usize {
    let (base, frames, first_step) = cursor;
    let (lo, span) = window_span(n, cursor, ramp);
    let Some(window) = scratch.window.get(..span.min(SCRATCH)).map(<[_]>::len) else {
        return 0;
    };
    (0..n.min(scratch.raw.len()) as u64)
        .take_while(|&i| {
            let x = base + ramp.travel(first_step, frames + i) - lo as f64;
            reads(window, x, ramp.step_at(first_step, frames + i))
        })
        .count()
}

/// Interpolates `n` frames from `window` (starting at unrolled position `lo`)
/// into `raw` along the cursor `(base, frames, first_step)` and `ramp`.
pub(crate) fn interpolate_window(
    window: &[[f32; 2]],
    raw_buf: &mut [[f32; 2]],
    lo: i64,
    n: usize,
    (base, frames, first_step): (f64, u64, f64),
    ramp: Ramp,
    cached_bank: Option<&'static SincBank>,
) -> usize {
    // Fast paths for constant step (`ramp.per_frame == 0.0`): unity copy,
    // SIMD Hermite (`step <= 1.0`), or SIMD banked sinc (`step > 1.0`).
    if ramp.per_frame == 0.0
        && n > 0
        && let Some(raw) = raw_buf.get_mut(..n)
    {
        if first_step == 1.0
            && base.fract() == 0.0
            && let Ok(start) = usize::try_from(base as i64 + frames as i64 - lo)
            && start >= 1
            && start + n + 2 <= window.len()
            && let Some(src) = window.get(start..start + n)
        {
            raw.copy_from_slice(src);
            return n;
        }
        let base_rel = base + first_step * frames as f64 - lo as f64;
        let end_rel = base_rel + first_step * (n - 1) as f64;
        if first_step <= 1.0 {
            if base_rel >= 1.0 && end_rel.is_finite() {
                let b0 = base_rel.floor() as usize;
                let b_last = end_rel.floor() as usize;
                if b_last + 3 <= window.len()
                    && let Some(active) = window.get(b0 - 1..b_last + 3)
                {
                    let main_n = raw.len() & !3;
                    if main_n > 0
                        && let Some(main_raw) = raw.get_mut(..main_n)
                    {
                        kontra_dsp_core::simd::hermite_const_stereo(
                            active,
                            main_raw,
                            base_rel - b0 as f64,
                            first_step,
                        );
                    }
                    if main_n < raw.len() {
                        let rem_rel = base_rel + first_step * main_n as f64;
                        let rb0 = rem_rel.floor() as usize;
                        let mut padded = [[0.0f32; 2]; 8];
                        if let Some(src) = window.get(rb0 - 1..) {
                            let copy_n = src.len().min(padded.len());
                            if let (Some(d), Some(s)) =
                                (padded.get_mut(..copy_n), src.get(..copy_n))
                            {
                                d.copy_from_slice(s);
                            }
                        }
                        let mut tmp = [[0.0f32; 2]; 4];
                        kontra_dsp_core::simd::hermite_const_stereo(
                            &padded,
                            &mut tmp,
                            rem_rel - rb0 as f64,
                            first_step,
                        );
                        let rem_n = raw.len() - main_n;
                        if let (Some(dst), Some(src)) = (raw.get_mut(main_n..), tmp.get(..rem_n)) {
                            dst.copy_from_slice(src);
                        }
                    }
                    return raw.len();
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
                base_rel,
                first_step,
            );
        }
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
                // Find the maximal contiguous sub-run inside this single SincBank.
                let remain = limit - i;
                let mut run = remain;
                if ramp.per_frame > 0.0 && k0 < ramp.frames {
                    let max_k = ((bank.max_step - first_step) / ramp.per_frame).floor();
                    if max_k >= k0 as f64 {
                        run = run.min((max_k as u64 - k0 + 1) as usize);
                    } else {
                        run = 1;
                    }
                } else if ramp.per_frame < 0.0 && k0 < ramp.frames {
                    // cur_step > bank.min_step strictly
                    let max_k = ((bank.min_step - first_step) / ramp.per_frame).ceil() - 1.0;
                    if max_k >= k0 as f64 {
                        run = run.min((max_k as u64 - k0 + 1) as usize);
                    } else {
                        run = 1;
                    }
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
            let k = (SINC_TABLE_LEN as f64 / SINC_LOBES as f64 * scale) as f32;
            let (frac, half) = (frac as f32, half as f32);
            let (mut acc_l, mut acc_r, mut w_sum) = (0.0f32, 0.0f32, 0.0f32);
            for (j, t) in taps.iter().enumerate() {
                let w = sinc_at(&SINC_TABLE, k, (j as f32 - half - frac).abs());
                acc_l += t[0] * w;
                acc_r += t[1] * w;
                w_sum += w;
            }
            if let Some(frame) = raw_buf.get_mut(i) {
                *frame = if w_sum.abs() > 1e-12 {
                    [acc_l / w_sum, acc_r / w_sum]
                } else {
                    [0.0, 0.0]
                };
            }
        } else {
            let b = x.floor() as usize;
            let t = (x - b as f64) as f32;
            let Some(&[y0, y1, y2, y3]) = b.checked_sub(1).and_then(|s| window.get(s..b + 3))
            else {
                break;
            };
            if let Some(frame) = raw_buf.get_mut(i) {
                *frame = hermite_stereo(y0, y1, y2, y3, t);
            }
        }
        filled += 1;
    }
    filled
}
