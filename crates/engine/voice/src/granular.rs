//! Real-time, zero-allocation Hann-windowed overlap-add granular voice engine
//! (`kontra_ir::Generator::Granular`).
//!
//! Uses a fixed-size inline grain pool ([`MAX_GRAINS`]) and reads directly from
//! a [`Region`]'s resident/streamed [`kontra_stream::Sample`] pages via
//! caller-provided scratch buffers, allocating nothing on the audio thread.
//! Grains spawn no faster than the pool frees a slot, so none is cut short.

use kontra_stream::{Decoded, Mix, StreamClient};

use crate::zone::Region;

/// Maximum simultaneously active grains per voice (inline, zero allocation).
pub const MAX_GRAINS: usize = 16;

/// Declarative granular synthesis parameters prepared per group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GranularSpec {
    /// Grain duration in milliseconds (clamped to `>= 2.0`).
    pub grain_ms: f32,
    /// Grain spawn density in grains per second (clamped to `0.1..=200.0`,
    /// and to [`MAX_GRAINS`] per grain length).
    pub density: f32,
    /// Normalized cloud center within `region.start..region.end` (`0.0..=1.0`).
    pub position: f32,
    /// Additional grain pitch shift in semitones on top of the note's pitch.
    pub pitch_semitones: f32,
    /// Stereo pan and subtle position scatter amount (`0.0..=1.0`).
    pub spread: f32,
}

#[derive(Clone, Copy, Debug)]
struct Grain {
    active: bool,
    /// Current fractional source frame in `region.start..region.end`.
    pos: f64,
    /// Frames already emitted by this grain.
    age: u32,
    /// Total duration of this grain in output frames (`>= 4`).
    len: u32,
    /// Equal-power stereo pan weights.
    pan_l: f32,
    pan_r: f32,
}

impl Grain {
    const EMPTY: Self = Self {
        active: false,
        pos: 0.0,
        age: 0,
        len: 4,
        pan_l: 1.0,
        pan_r: 1.0,
    };
}

/// Per-voice real-time granular synthesizer state (inline, zero heap allocation).
#[derive(Clone, Copy, Debug)]
pub struct Granular {
    spec: GranularSpec,
    grains: [Grain; MAX_GRAINS],
    spawn_accum: f32,
    rng: u64,
    output_rate: f32,
}

/// `v` clamped to `lo..=hi`, or `fallback` when not finite.
fn finite(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

impl Granular {
    /// Creates a granular generator ready to fire its first grain immediately.
    #[must_use]
    pub fn new(spec: GranularSpec, output_rate: u32) -> Self {
        let rate = output_rate.max(1) as f32;
        let seed = (spec.position.to_bits() as u64)
            ^ ((spec.grain_ms.to_bits() as u64).rotate_left(17))
            ^ ((spec.density.to_bits() as u64).rotate_left(33))
            ^ 0x9E37_79B9_7F4A_7C15;
        Self {
            spec: GranularSpec {
                grain_ms: if spec.grain_ms.is_finite() {
                    spec.grain_ms.max(2.0)
                } else {
                    50.0
                },
                density: finite(spec.density, 0.1, 200.0, 12.0),
                position: finite(spec.position, 0.0, 1.0, 0.0),
                pitch_semitones: finite(spec.pitch_semitones, -48.0, 48.0, 0.0),
                spread: finite(spec.spread, 0.0, 1.0, 0.0),
            },
            grains: [Grain::EMPTY; MAX_GRAINS],
            // Fire the first grain on frame 0 so notes have zero onset latency.
            spawn_accum: 1.0,
            rng: if seed == 0 { 1 } else { seed },
            output_rate: rate,
        }
    }

    #[inline]
    fn next_unit_f32(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        // 24-bit mantissa uniform in [0, 1).
        ((x >> 40) as u32) as f32 * (1.0 / 16_777_216.0)
    }

    /// Renders `out.len()` stereo frames into `out`, returning the number of
    /// missing (non-resident) source frames encountered.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        region: &Region,
        client: &StreamClient,
        mix: Option<&Mix>,
        decoded: &mut Decoded,
        scratch_win: &mut [[f32; 2]],
        step: f64,
        out: &mut [[f32; 2]],
    ) -> u32 {
        out.fill([0.0; 2]);
        let start_f = region.start;
        let end_f = region.end.min(region.sample.frames());
        let region_len = end_f.saturating_sub(start_f);
        if region_len < 2 || out.is_empty() || scratch_win.len() < 4 {
            return 0;
        }

        let grain_len = ((self.spec.grain_ms * 0.001 * self.output_rate).round() as u32).max(4);
        // ponytail: a cloud asking for more than MAX_GRAINS grains at once
        // plays MAX_GRAINS, spawned no faster than the pool frees a slot.
        let spawn_rate =
            (self.spec.density / self.output_rate).min(MAX_GRAINS as f32 / (grain_len + 1) as f32);
        let pitch_mul = 2.0_f64.powf(f64::from(self.spec.pitch_semitones) / 12.0);
        let grain_step = (step * pitch_mul).clamp(0.01, 16.0);

        // Normalize by sqrt(expected concurrent grains) for consistent loudness across densities.
        let expected_overlap = (spawn_rate * grain_len as f32).max(1.0);
        let norm = 1.0 / expected_overlap.sqrt();

        // Each grain spawns on its own frame, after the grains before it have
        // played up to there, so one that ended earlier in the block has
        // freed its slot whatever the block size.
        let mut missing = 0u32;
        let mut at = 0;
        while at < out.len() {
            if self.spawn_accum >= 1.0 {
                self.spawn_accum -= 1.0;
                self.spawn_grain(start_f, end_f, grain_len);
            }
            self.spawn_accum += spawn_rate;
            let mut next = at + 1;
            while next < out.len() && self.spawn_accum < 1.0 {
                self.spawn_accum += spawn_rate;
                next += 1;
            }
            let span = out.get_mut(at..next).unwrap_or_default();
            missing += self.render_grains(
                region,
                client,
                mix,
                decoded,
                scratch_win,
                (grain_step, norm),
                span,
            );
            at = next;
        }
        missing
    }

    /// Adds every active grain's next `out.len()` frames into `out`,
    /// returning the missing source frames.
    #[allow(clippy::too_many_arguments)]
    fn render_grains(
        &mut self,
        region: &Region,
        client: &StreamClient,
        mix: Option<&Mix>,
        decoded: &mut Decoded,
        scratch_win: &mut [[f32; 2]],
        (grain_step, norm): (f64, f32),
        out: &mut [[f32; 2]],
    ) -> u32 {
        let start_f = region.start;
        let end_f = region.end.min(region.sample.frames());
        let region_len = end_f.saturating_sub(start_f);
        let max_pos = (end_f - 1) as f64;
        let min_pos = start_f as f64;
        // The voice's own interpolators: Hermite at or below the recorded
        // rate, the band-limited sinc bank above it, so a grain pitched up
        // does not fold back. A chunk's window holds their taps either side.
        let bank = crate::resample::SincBank::of(grain_step);
        // The bank reads `padded_frames` taps from `half` before the centre.
        let (before, after) = bank.map_or((1, 2), |b| (b.half, b.padded_frames - b.half));
        let fit = ((scratch_win.len().saturating_sub(before + after + 4) as f64 / grain_step)
            .floor() as usize)
            .max(1);
        let mut missing = 0u32;

        for grain in &mut self.grains {
            if !grain.active {
                continue;
            }
            let mut block_pos = 0;

            while block_pos < out.len() && grain.age < grain.len {
                let remain_out = out.len() - block_pos;
                let remain_grain = (grain.len - grain.age) as usize;
                // A chunk ends where the grain wraps to the region's start,
                // so its window holds one stretch of the source.
                let to_wrap = (((max_pos - grain.pos) / grain_step).ceil() as usize).max(1);
                let count = remain_out.min(remain_grain).min(fit).min(to_wrap);
                let first = grain.pos.floor() as i64 - before as i64;
                let last =
                    (grain.pos + (count - 1) as f64 * grain_step).floor() as i64 + after as i64 + 1;
                let span = usize::try_from(last - first + 1)
                    .unwrap_or(0)
                    .min(scratch_win.len());
                let Some(win) = scratch_win.get_mut(..span) else {
                    break;
                };
                missing += fill_source(region, client, mix, decoded, (start_f, end_f), first, win);

                // Incremental double-precision complex phasor for Hann window:
                // zero per-sample `cos()` calls, exact to < 1e-12 across the chunk.
                let d_angle = std::f64::consts::TAU / f64::from(grain.len);
                let (sin_d, cos_d) = d_angle.sin_cos();
                let (mut sin_p, mut cos_p) = (f64::from(grain.age) * d_angle).sin_cos();
                let gain_l = 0.5 * norm * grain.pan_l;
                let gain_r = 0.5 * norm * grain.pan_r;
                let origin = first as f64;
                let dst_slice = out
                    .get_mut(block_pos..block_pos + count)
                    .unwrap_or_default();
                for dst in dst_slice {
                    let [sl, sr] = read_at(win, grain.pos - origin, bank);

                    // Hann window: 0.5 * (1 - cos(2*pi*age/len)), pre-scaled by norm * pan.
                    let hann = 1.0 - cos_p as f32;
                    dst[0] += sl * (hann * gain_l);
                    dst[1] += sr * (hann * gain_r);

                    let next_cos = cos_p * cos_d - sin_p * sin_d;
                    let next_sin = sin_p * cos_d + cos_p * sin_d;
                    cos_p = next_cos;
                    sin_p = next_sin;

                    grain.pos += grain_step;
                    grain.age += 1;
                }
                if grain.pos >= max_pos {
                    // Wrap cleanly inside the region window so sustained clouds never stall.
                    grain.pos = min_pos + (grain.pos - min_pos) % (region_len as f64);
                }
                block_pos += count;
            }

            if grain.age >= grain.len {
                grain.active = false;
            }
        }

        missing
    }

    fn spawn_grain(&mut self, start_f: u64, end_f: u64, len: u32) {
        // A full pool skips the grain: taking a slot would cut its grain
        // short, a click. The spawn rate keeps this to rounding.
        let Some(slot) = self.grains.iter().position(|g| !g.active) else {
            return;
        };

        let span = end_f.saturating_sub(start_f) as f64;
        let jitter = (self.next_unit_f32() * 2.0 - 1.0) * 0.05 * self.spec.spread;
        let norm_pos = (self.spec.position + jitter).clamp(0.0, 1.0);
        let pos = start_f as f64 + f64::from(norm_pos) * (span - 1.0).max(0.0);

        let pan = (self.next_unit_f32() * 2.0 - 1.0) * self.spec.spread;
        let angle = (pan + 1.0) * 0.25 * std::f32::consts::PI;
        let (pan_l, pan_r) = if self.spec.spread > 0.0 {
            (
                angle.cos() * std::f32::consts::SQRT_2,
                angle.sin() * std::f32::consts::SQRT_2,
            )
        } else {
            (1.0, 1.0)
        };

        if let Some(g) = self.grains.get_mut(slot) {
            *g = Grain {
                active: true,
                pos,
                age: 0,
                len,
                pan_l,
                pan_r,
            };
        }
    }
}

/// Fills `win` with the source frames from `first` on (it may start before
/// the sample): the region's frames, silence outside `start..end`. Returns
/// the frames not in memory.
fn fill_source(
    region: &Region,
    client: &StreamClient,
    mix: Option<&Mix>,
    decoded: &mut Decoded,
    (start, end): (u64, u64),
    first: i64,
    win: &mut [[f32; 2]],
) -> u32 {
    let len = win.len();
    let at = |frame: u64| {
        usize::try_from(
            i64::try_from(frame)
                .unwrap_or(i64::MAX)
                .saturating_sub(first),
        )
        .unwrap_or(0)
        .min(len)
    };
    let (from, to) = (at(start), at(end));
    let (head, rest) = win.split_at_mut(from);
    head.fill([0.0; 2]);
    let (body, tail) = rest.split_at_mut(to.saturating_sub(from));
    tail.fill([0.0; 2]);
    if body.is_empty() {
        return 0;
    }
    let source = u64::try_from(first.saturating_add(from as i64)).unwrap_or(0);
    region
        .sample
        .read_cached(client, source, body, mix, Some(decoded))
        .missing
}

/// The frame at window position `x`: through the sinc `bank`'s kernel when
/// there is one, Hermite otherwise; silence where the window ends.
#[inline]
fn read_at(win: &[[f32; 2]], x: f64, bank: Option<&crate::resample::SincBank>) -> [f32; 2] {
    if let Some(bank) = bank {
        let centre = x.round();
        return usize::try_from(centre as i64 - bank.half as i64)
            .ok()
            .and_then(|from| win.get(from..from + bank.padded_frames))
            .and_then(|taps| bank.read(taps, x - centre))
            .unwrap_or([0.0; 2]);
    }
    let b = x.floor();
    let t = (x - b) as f32;
    match usize::try_from(b as i64 - 1)
        .ok()
        .and_then(|from| win.get(from..from + 4))
    {
        Some(&[y0, y1, y2, y3]) => crate::resample::hermite_stereo(y0, y1, y2, y3, t),
        _ => [0.0; 2],
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::f32::consts::TAU;
    use std::sync::Arc;

    use kontra_stream::{BlobKey, Encoding, LoadRequest, MemSource, SampleFmt, Store, StoreConfig};

    use super::*;

    fn sine_region(store: &mut Store, frames: usize, hz: f32, rate: u32) -> Region {
        tone_region(store, frames, |i| (TAU * hz * i as f32 / rate as f32).sin())
    }

    /// A mono region whose frame `i` is `tone(i)`.
    fn tone_region(store: &mut Store, frames: usize, tone: impl Fn(usize) -> f32) -> Region {
        let mut bytes = Vec::with_capacity(frames * 4);
        for i in 0..frames {
            bytes.extend_from_slice(&tone(i).to_le_bytes());
        }
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let sample = store
            .load_many_now(vec![LoadRequest {
                key: BlobKey {
                    file: "<grain-test>".into(),
                    offset: 0,
                    fmt,
                },
                source: Arc::new(MemSource::new(fmt, bytes)),
                frames: frames as u64,
                pin: std::iter::once(0..frames as u64).collect(),
            }])
            .into_iter()
            .next()
            .unwrap()
            .unwrap();
        Region {
            sample,
            start: 0,
            end: frames as u64,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        }
    }

    /// The level in dB of the `hz` component of `x` (Hann-windowed).
    fn tone_db(x: &[f32], hz: f64, rate: u32) -> f64 {
        let n = x.len() as f64;
        let w = std::f64::consts::TAU * hz / f64::from(rate);
        let (mut re, mut im) = (0.0, 0.0);
        for (i, &v) in x.iter().enumerate() {
            let hann = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n).cos();
            let (s, c) = (w * i as f64).sin_cos();
            re += f64::from(v) * hann * c;
            im -= f64::from(v) * hann * s;
        }
        20.0 * ((re * re + im * im).sqrt() * 4.0 / n).max(1e-12).log10()
    }

    /// A grain pitched up reads through the voice's band-limited kernel: a
    /// tone the shift carries 1.5 times past Nyquist (where the voice's own
    /// reads reject it by more than 50 dB) is not folded back into the band.
    #[test]
    fn a_grain_pitched_up_an_octave_does_not_fold_back() {
        const RATE: u32 = 48_000;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        // 3 kHz plays at 6 kHz; 18 kHz would play at 36 kHz, past Nyquist,
        // and fold back to 12 kHz.
        let tone = |i: usize| {
            let t = i as f32 / RATE as f32;
            0.4 * (TAU * 3_000.0 * t).sin() + 0.4 * (TAU * 18_000.0 * t).sin()
        };
        let region = tone_region(&mut store, 48_000, tone);
        let client = store.client();
        let mut decoded = Decoded::new();
        let mut scratch = vec![[0.0; 2]; 512];
        let mut gran = Granular::new(
            GranularSpec {
                grain_ms: 40.0,
                density: 50.0,
                position: 0.3,
                pitch_semitones: 12.0,
                spread: 0.0,
            },
            RATE,
        );
        let mut out = vec![[0.0; 2]; 32_768];
        for chunk in out.chunks_mut(256) {
            gran.render(
                &region,
                &client,
                None,
                &mut decoded,
                &mut scratch,
                1.0,
                chunk,
            );
        }
        let left: Vec<f32> = out[8_192..24_576].iter().map(|f| f[0]).collect();
        let kept = tone_db(&left, 6_000.0, RATE);
        let folded = tone_db(&left, 12_000.0, RATE);
        assert!(
            folded - kept < -50.0,
            "the folded tone is {:.1} dB under the kept one",
            kept - folded
        );
    }

    #[test]
    fn granular_renders_smooth_audible_stereo_cloud_with_spread() {
        const RATE: u32 = 48_000;
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let region = sine_region(&mut store, 8192, 440.0, RATE);
        let client = store.client();
        let mut decoded = Decoded::new();
        let mut scratch = vec![[0.0; 2]; 512];

        let mut gran = Granular::new(
            GranularSpec {
                grain_ms: 40.0,
                density: 30.0,
                position: 0.25,
                pitch_semitones: 0.0,
                spread: 0.8,
            },
            RATE,
        );
        let mut out = vec![[0.0; 2]; 4096];
        let mut missing = 0;
        for chunk in out.chunks_mut(256) {
            missing += gran.render(
                &region,
                &client,
                None,
                &mut decoded,
                &mut scratch,
                1.0,
                chunk,
            );
        }
        assert_eq!(missing, 0);
        let peak_l = out.iter().map(|f| f[0].abs()).fold(0.0_f32, f32::max);
        let peak_r = out.iter().map(|f| f[1].abs()).fold(0.0_f32, f32::max);
        let diff = out
            .iter()
            .map(|f| (f[0] - f[1]).abs())
            .fold(0.0_f32, f32::max);
        assert!(peak_l > 0.2 && peak_l < 4.0, "peak_l={peak_l}");
        assert!(peak_r > 0.2 && peak_r < 4.0, "peak_r={peak_r}");
        assert!(
            diff > 0.05,
            "spread must produce stereo decorrelation: {diff}"
        );
    }
}
