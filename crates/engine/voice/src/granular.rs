//! Real-time, zero-allocation granular voice engine
//! (`kontra_ir::Generator::Granular`).
//!
//! The cloud renders through `moose-grain`: an inline pool of
//! [`MAX_GRAINS`], spawns on exact frames (the same at any block size), a
//! full pool skips a spawn rather than cut a grain, and the level follows
//! the grains that can play. This file supplies the reader: a region's
//! resident/streamed pages through caller-provided scratch, Hermite at or
//! below the recorded rate and the band-limited sinc bank above it,
//! silence outside the region's frames.

use kontra_stream::{Decoded, Mix, StreamClient};
use moose_grain::{Grain, GrainSource, Hann, Pool, Rng, Scatter, Scheduler, Shape};

use crate::zone::Region;

/// Maximum simultaneously active grains per voice (inline, zero allocation).
pub const MAX_GRAINS: usize = 256;

/// A grain's envelope.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum GrainEnvelope {
    /// `0.5 · (1 − cos 2πp)`.
    #[default]
    Hann,
    /// Polynomial shape: attack, plateau and curve.
    Shaped(Shape),
}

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
    /// Envelope (default Hann).
    pub envelope: GrainEnvelope,
    /// Per-grain pitch scatter, `±` semitones (default 0).
    pub pitch_spread: f32,
    /// Per-grain level drop range in `0..=1` (default 0).
    pub level_spread: f32,
    /// Probability in `0..=1` that a grain plays backwards (default 0).
    pub reverse_prob: f32,
}

impl Default for GranularSpec {
    fn default() -> Self {
        Self {
            grain_ms: 50.0,
            density: 12.0,
            position: 0.0,
            pitch_semitones: 0.0,
            spread: 0.0,
            envelope: GrainEnvelope::Hann,
            pitch_spread: 0.0,
            level_spread: 0.0,
            reverse_prob: 0.0,
        }
    }
}

/// `v` clamped to `lo..=hi`, or `fallback` when not finite.
fn finite(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

/// Per-voice real-time granular synthesizer state (inline, zero heap allocation).
#[derive(Clone, Copy, Debug)]
pub struct Granular {
    spec: GranularSpec,
    pool: Pool<(), MAX_GRAINS>,
    sched: Scheduler,
    rng: Rng,
    output_rate: f32,
}

impl Granular {
    /// Creates a granular generator ready to fire its first grain immediately.
    #[must_use]
    pub fn new(spec: GranularSpec, output_rate: u32) -> Self {
        let seed = spec.position.to_bits()
            ^ spec.grain_ms.to_bits().rotate_left(11)
            ^ spec.density.to_bits().rotate_left(23)
            ^ 0x9E37_79B9;
        let mut rng = Rng::default();
        rng.seed(seed);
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
                envelope: spec.envelope,
                pitch_spread: finite(spec.pitch_spread, 0.0, 48.0, 0.0),
                level_spread: finite(spec.level_spread, 0.0, 1.0, 0.0),
                reverse_prob: finite(spec.reverse_prob, 0.0, 1.0, 0.0),
            },
            pool: Pool::default(),
            // The first grain fires on frame 0: zero onset latency.
            sched: Scheduler::new(),
            rng,
            output_rate: output_rate.max(1) as f32,
        }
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
        if end_f.saturating_sub(start_f) < 2 || out.is_empty() || scratch_win.len() < 4 {
            return 0;
        }

        let spec = self.spec;
        let len = ((spec.grain_ms * 0.001 * self.output_rate).round() as u32).max(4);
        let rate = spec.density / self.output_rate;
        let interval = 1.0 / f64::from(moose_grain::capped_rate(rate, len, MAX_GRAINS));
        let norm = moose_grain::level_norm(rate, len, MAX_GRAINS);
        let base_step = step * 2.0_f64.powf(f64::from(spec.pitch_semitones) / 12.0);
        let scatter = Scatter {
            spray: 0.05 * spec.spread,
            pitch_semis: spec.pitch_spread,
            level: spec.level_spread,
            pan: spec.spread,
            reverse_prob: spec.reverse_prob,
        };
        let span = (end_f - start_f) as f64;
        let rng = &mut self.rng;
        let spawn = |_: &mut PageReader<'_>, _: usize| {
            let s = scatter.draw(rng);
            let norm_pos = (spec.position + s.offset).clamp(0.0, 1.0);
            let semis = f64::from(s.semitones) / 12.0;
            let abs_step = (base_step * semis.exp2()).clamp(0.01, 16.0);
            // The pan law keeps a centred grain at unity.
            let gain = moose_grain::pan_gains(s.pan)
                .map(|g| g * std::f32::consts::SQRT_2 * s.level * norm);
            let grain = Grain {
                pos: start_f as f64 + f64::from(norm_pos) * (span - 1.0).max(0.0),
                step: if s.reverse { -abs_step } else { abs_step },
                age: 0,
                len,
                gain,
                extra: (),
            };
            (Some(grain), interval)
        };
        let mut src = PageReader {
            region,
            client,
            mix,
            decoded,
            win: scratch_win,
            start: start_f,
            end: end_f,
        };
        let (pool, sched) = (&mut self.pool, &mut self.sched);
        match spec.envelope {
            GrainEnvelope::Hann => {
                moose_grain::render_cloud(pool, sched, &mut src, Hann, out, spawn)
            }
            self.spawn_accum += spawn_rate;
        }

        // Normalize by sqrt(expected concurrent grains) for consistent loudness across densities.
        let expected_overlap = (self.spec.density * self.spec.grain_ms * 0.001).max(1.0);
        let norm = 1.0 / expected_overlap.sqrt();
        let max_pos = (end_f - 1) as f64;
        let min_pos = start_f as f64;
        // The voice's own interpolators: Hermite at or below the recorded
        // rate, the band-limited sinc bank above it, so a grain pitched up
        // does not fold back. A chunk's window holds their taps either side.
        let bank = crate::SincBank::of(grain_step);
        let (before, after) = bank.map_or((1, 2), |b| (b.half, b.half + 1));
        let fit = ((scratch_win.len().saturating_sub(before + after + 4) as f64 / grain_step)
            .floor() as usize)
            .max(1);
        let mut missing = 0u32;

        for grain in &mut self.grains {
            if !grain.active {
                continue;
            }
            let mut block_pos = grain.delay as usize;
            grain.delay = 0;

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

/// The voice's reader for one region: fills a window of source frames per
/// chunk, then interpolates within it. Grains wrap inside the region.
struct PageReader<'a> {
    region: &'a Region,
    client: &'a StreamClient,
    mix: Option<&'a Mix>,
    decoded: &'a mut Decoded,
    win: &'a mut [[f32; 2]],
    start: u64,
    end: u64,
}

                    grain.pos += grain_step;
                    grain.age += 1;
                }
                if grain.pos >= max_pos {
                    // Wrap cleanly inside the region window so sustained clouds never stall.
                    grain.pos = min_pos + (grain.pos - min_pos) % (region_len as f64);
                }
                block_pos += count;
            }
            // Wrap inside the region so sustained clouds never stall.
            if grain.pos >= max_pos {
                grain.pos = min_pos + (grain.pos - min_pos) % region_len;
            } else if grain.pos < min_pos {
                grain.pos = max_pos - (max_pos - grain.pos) % region_len;
            }
            done += count;
        }
        missing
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
        Some(&[y0, y1, y2, y3]) => [
            crate::resample::hermite(y0[0], y1[0], y2[0], y3[0], t),
            crate::resample::hermite(y0[1], y1[1], y2[1], y3[1], t),
        ],
        _ => [0.0; 2],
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
fn read_at(win: &[[f32; 2]], x: f64, bank: Option<&crate::SincBank>) -> [f32; 2] {
    if let Some(bank) = bank {
        let centre = x.round();
        return usize::try_from(centre as i64 - bank.half as i64)
            .ok()
            .and_then(|from| win.get(from..from + 2 * bank.half + 1))
            .and_then(|taps| bank.read(taps, x - centre))
            .unwrap_or([0.0; 2]);
    }
    let b = x.floor();
    let t = (x - b) as f32;
    match usize::try_from(b as i64 - 1)
        .ok()
        .and_then(|from| win.get(from..from + 4))
    {
        Some(&[y0, y1, y2, y3]) => [
            crate::hermite(y0[0], y1[0], y2[0], y3[0], t),
            crate::hermite(y0[1], y1[1], y2[1], y3[1], t),
        ],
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
                ..GranularSpec::default()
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
