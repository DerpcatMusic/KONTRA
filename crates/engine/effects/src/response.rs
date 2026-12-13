//! A convolution response decoded and shaped off the audio thread.

use kontra_ir as ir;

/// Longest response: 20 s at 192 kHz.
const MAX_RESPONSE: u64 = 20 * 192_000;

/// `impulse`'s sample decoded, prepared and at `rate`.
/// `sample` prepared as `impulse` says, at `rate`. Not real-time.
pub fn response(sample: &ir::Sample, impulse: &ir::Impulse, rate: u32) -> Result<Response, String> {
    let (from, frames) =
        kontra_stream::decode(sample, MAX_RESPONSE).map_err(|e| format!("{}: {e}", sample.name))?;
    let (left, right): (Vec<f32>, Vec<f32>) = frames.iter().map(|f| (f[0], f[1])).unzip();
    let (er_cuts, lr_cuts) = impulse
        .cuts
        .map_or(([20.0, f32::INFINITY], [20.0, f32::INFINITY]), |c| {
            (c.early, c.late)
        });
    let boundary = impulse.effective_er_lr_boundary().map_or(
        kontra_dsp::reverb::shape::ErLrBoundary::Auto,
        kontra_dsp::reverb::shape::ErLrBoundary::Fraction,
    );
    let er_lr = kontra_dsp::reverb::ErLrConfig {
        boundary,
        er_size: impulse.size[0],
        lr_size: impulse.size[1],
        er_cuts,
        lr_cuts,
        reverse: impulse.reverse,
        ..Default::default()
    };
    let (mut left, mut right) =
        kontra_dsp::reverb::shape_er_lr_ir(&left, &right, from, &er_lr, usize::MAX);
    if impulse.length < 1.0 || impulse.window_whole {
        window([&mut left, &mut right], impulse.length);
    }
    if let Some(knots) = impulse.envelope {
        apply_clamped_knots([&mut left, &mut right], knots);
    }
    if let Some([l, r]) = impulse.mix {
        for (a, b) in left.iter_mut().zip(&mut right) {
            (*a, *b) = (l[0] * *a + l[1] * *b, r[0] * *a + r[1] * *b);
        }
    }
    // At most a second of predelay, and never more than a capped response holds.
    let most = (MAX_RESPONSE * u64::from(from) / u64::from(rate.max(1))) as usize;
    let delay = ((impulse.predelay_ms.clamp(0.0, 1000.0) * from as f32 * 0.001) as usize).min(most);
    for c in [&mut left, &mut right] {
        c.splice(0..0, std::iter::repeat_n(0.0, delay));
    }
    Ok(resample_with_divisor(
        left,
        right,
        from,
        rate,
        impulse.rate_divisor,
        impulse.normalize,
    ))
}

/// Applies 8-knot `[time_frac, db]` amplitude shaping across the entire
/// response, holding the boundary gains outside `[first_knot, last_knot]`.
fn apply_clamped_knots(channels: [&mut Vec<f32>; 2], knots: [[f32; 2]; 8]) {
    let mut sorted = knots.map(|[x, db]| {
        (
            x.clamp(0.0, 1.0),
            10.0f32.powf(db.clamp(-96.0, 24.0) / 20.0),
        )
    });
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (first_x, first_g) = sorted[0];
    let (last_x, last_g) = sorted[7];
    let [l, r] = channels;
    let len = l.len().max(r.len());
    let first_at = ((len as f32 * first_x) + 0.5) as usize;
    let last_at = ((len as f32 * last_x) + 0.5) as usize;
    kontra_dsp::reverb::shape::envelope([l.as_mut_slice(), r.as_mut_slice()], knots);
    for c in [l, r] {
        let n = c.len();
        for v in c.iter_mut().take(first_at.min(n)) {
            *v *= first_g;
        }
        for v in c.iter_mut().skip(last_at.min(n)) {
            *v *= last_g;
        }
    }
}

/// The first `max(2, length·frames)` frames of each channel, faded to
/// silence by `(1 + cos(π·i/(n + 1)))/2`; gains under 1e-10 are silence.
fn window(channels: [&mut Vec<f32>; 2], length: f32) {
    for c in channels {
        let n = ((c.len() as f32 * length.max(0.0)).round() as usize)
            .max(2)
            .min(c.len());
        c.truncate(n);
        let step = std::f32::consts::PI / (n + 1) as f32;
        for (i, x) in c.iter_mut().enumerate() {
            let w = ((i as f32 * step).cos() + 1.0) * 0.5;
            *x *= if w >= 1e-10 { w } else { 0.0 };
        }
    }
}

/// A prepared impulse response.
#[derive(Clone, Debug, PartialEq)]
pub struct Response {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

fn resample_with_divisor(
    mut left: Vec<f32>,
    mut right: Vec<f32>,
    from: u32,
    to: u32,
    rate_divisor: f32,
    normal: Option<ir::Normalize>,
) -> Response {
    if let Some(n) = normal.filter(|n| !n.after_resample) {
        normalize(&mut left, &mut right, n);
    }
    let most = MAX_RESPONSE as usize;
    let mut left = kontra_dsp::reverb::shape::resample(&left, from, to, most);
    let mut right = kontra_dsp::reverb::shape::resample(&right, from, to, most);
    if rate_divisor.is_finite() && rate_divisor > 1.01 {
        let sub_rate = ((to as f32 / rate_divisor).round() as u32).clamp(4_000, to.max(4_000));
        if sub_rate < to {
            left = kontra_dsp::reverb::shape::resample(&left, to, sub_rate, most);
            left = kontra_dsp::reverb::shape::resample(&left, sub_rate, to, most);
            right = kontra_dsp::reverb::shape::resample(&right, to, sub_rate, most);
            right = kontra_dsp::reverb::shape::resample(&right, sub_rate, to, most);
        }
    }
    if let Some(n) = normal.filter(|n| n.after_resample) {
        normalize(&mut left, &mut right, n);
    }
    Response { left, right }
}

#[cfg(test)]
fn resample(
    left: Vec<f32>,
    right: Vec<f32>,
    from: u32,
    to: u32,
    normal: Option<ir::Normalize>,
) -> Response {
    resample_with_divisor(left, right, from, to, 1.0, normal)
}

fn normalize(left: &mut [f32], right: &mut [f32], n: ir::Normalize) {
    let energy = |c: &[f32]| c.iter().map(|&v| f64::from(v * v)).sum::<f64>();
    let (l, r) = (energy(left), energy(right));
    let e = match n.channels {
        ir::EnergyChannels::Loudest => l.max(r),
        ir::EnergyChannels::Mean => (l + r) * 0.5,
    };
    if e > f64::from(n.floor) {
        let gain = (n.energy / e as f32).sqrt().min(n.max_gain);
        left.iter_mut()
            .chain(right.iter_mut())
            .for_each(|v| *v *= gain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shorter_length_keeps_its_share_faded_by_a_raised_cosine() {
        let (mut l, mut r) = (vec![1.0f32; 1000], vec![1.0f32; 1000]);
        window([&mut l, &mut r], 0.25);
        assert_eq!(l.len(), 250);
        // (1 + cos(π·i/251))/2: whole at the start, half at the middle, near silence at the end.
        assert_eq!(l[0], 1.0);
        assert!((l[125] - 0.5).abs() < 0.01, "{}", l[125]);
        assert!(l[249] < 1e-3 && l[249] > 0.0);
        assert_eq!(l, r);
    }

    #[test]
    fn normalization_can_follow_rate_conversion() {
        let wave: Vec<f32> = (0..8192)
            .map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / 96_000.0).sin())
            .collect();
        let n = ir::Normalize {
            energy: 1.0,
            max_gain: 1e5,
            floor: 0.0,
            channels: ir::EnergyChannels::Mean,
            after_resample: true,
        };
        let after = resample(wave.clone(), wave.clone(), 96_000, 48_000, Some(n));
        let before = resample(
            wave.clone(),
            wave,
            96_000,
            48_000,
            Some(ir::Normalize {
                after_resample: false,
                ..n
            }),
        );
        let energy = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>();
        assert!((energy(&after.left) - 1.0).abs() < 1e-5);
        assert!((energy(&before.left) - 0.5).abs() < 0.005);
    }

    #[test]
    fn stereo_energy_can_use_the_mean_or_loudest_channel() {
        let n = ir::Normalize {
            energy: 1.0,
            max_gain: 1e5,
            floor: 0.0,
            channels: ir::EnergyChannels::Mean,
            after_resample: true,
        };
        let (mut left, mut right) = ([1.0, 0.0], [0.0, 0.0]);
        normalize(&mut left, &mut right, n);
        assert!((left[0] - std::f32::consts::SQRT_2).abs() < 1e-6);
        assert_eq!(right, [0.0, 0.0]);
        let (mut left, mut right) = ([1.0, 0.0], [0.0, 0.0]);
        normalize(
            &mut left,
            &mut right,
            ir::Normalize {
                channels: ir::EnergyChannels::Loudest,
                ..n
            },
        );
        assert_eq!(left, [1.0, 0.0]);
    }
}
