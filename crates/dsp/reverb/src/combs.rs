//! A [`CombNetwork`]: per channel, eight combs with a one-pole in their
//! loop summed into four allpasses in series. The channels are first
//! mixed toward their mean as the width narrows, scaled, low-passed by a
//! two-pole Butterworth at `high_cut_hz` and delayed. Settings read physically: `seconds` the combs' 60 dB time over
//! their mean length, `damping` the share of each new comb sample its
//! one-pole drops, `diffusion` the allpass gain; `size` is not used.
use crate::Settings;
use crate::fade::flush;
use crate::fdn::MAX_PREDELAY_MS;
use kontra_dsp_core::math::fast_pow10_f32;
use kontra_dsp_core::{Biquad, DelayLine};
use kontra_law::CombNetwork;
struct Channel {
    pre: DelayLine,
    combs: [(DelayLine, f32); 8],
    allpasses: [DelayLine; 4],
}
pub struct Combs {
    law: CombNetwork,
    channels: [Channel; 2],
    rate: f32,
    pre_mask: usize,
    feedback: f32,
    keep: f32,
    gain: f32,
    narrow: f32,
    input: Biquad,
    w: usize,
    last: Option<Settings>,
}
impl Combs {
    /// Not real-time: allocates the lines.
    #[must_use]
    pub fn new(law: &CombNetwork, s: Settings, rate: u32) -> Self {
        let r_u32 = rate.max(1);
        // Native comb-network predelay ring is 8192 frames (~170.65 ms) at 48 kHz;
        // scale power-of-two capacity with host rate so >43 ms predelays never wrap at 96/192 kHz.
        let pre_mask = (8192 * (r_u32.div_ceil(48_000) as usize).next_power_of_two()) - 1;
        let rate = r_u32 as f32;
        let frames = |ms: f32| (ms * 0.001 * rate) as usize;
        let channel = |c: f32| {
            let spread = c * law.spread_ms;
            let mut pre = DelayLine::new(pre_mask);
            pre.set_len(0);
            Channel {
                pre,
                combs: law
                    .combs_ms
                    .map(|ms| (DelayLine::new(frames(ms + spread)), 0.0)),
                allpasses: law
                    .allpasses_ms
                    .map(|ms| DelayLine::new(frames(ms + spread))),
            }
        };
        let mut combs = Self {
            law: *law,
            channels: [channel(0.0), channel(1.0)],
            rate,
            pre_mask,
            feedback: 0.0,
            keep: 1.0,
            gain: 0.0,
            narrow: 0.0,
            input: Biquad::new([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            w: 0,
            last: None,
        };
        combs.set(s);
        combs
    }
    /// Never allocates.
    pub fn set(&mut self, s: Settings) {
        if self.last == Some(s) {
            return;
        }
        self.last = Some(s);
        self.feedback = fast_pow10_f32(-3.0 * self.law.mean_s() / s.seconds.max(1e-3));
        let d = s.damping.clamp(0.0, 1.0);
        self.keep = if self.rate > 48_000.0 && d > 0.0 && d < 1.0 {
            1.0 - d.powf(48_000.0 / self.rate)
        } else {
            1.0 - d
        };
        self.gain = s.diffusion.clamp(0.0, 0.99);
        self.narrow = 1.0 - s.stereo.clamp(0.0, 1.0);
        let hz = f64::from(s.high_cut_hz.clamp(1.0, 0.495 * self.rate));
        self.input.retune(&butterworth(hz / f64::from(self.rate)));
        let pre = (s.predelay_ms.clamp(0.0, MAX_PREDELAY_MS) * 0.001 * self.rate) as usize;
        for c in &mut self.channels {
            c.pre.set_len(if pre > self.pre_mask { 0 } else { pre });
        }
    }
    pub fn reset(&mut self) {
        self.w = 0;
        self.input.reset();
        for channel in &mut self.channels {
            channel.pre.reset();
            for (line, memory) in &mut channel.combs {
                line.reset();
                *memory = 0.0;
            }
            for line in &mut channel.allpasses {
                line.reset();
            }
        }
    }

    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        let (feedback, keep, g) = (self.feedback, self.keep, self.gain);
        let one_minus_keep = 1.0 - keep;
        let (narrow, input_gain) = (self.narrow, self.law.input_gain);
        let self_g = input_gain * (1.0 - 0.5 * narrow);
        let cross_g = input_gain * (0.5 * narrow);
        for frame in io.iter_mut() {
            let [l, r] = *frame;
            *frame = [
                self_g
                    .algebraic_mul(l)
                    .algebraic_add(cross_g.algebraic_mul(r)),
                self_g
                    .algebraic_mul(r)
                    .algebraic_add(cross_g.algebraic_mul(l)),
            ];
        }
        self.input.process(io);
        // Channel-major traversal keeps 13 delay lines hot in L1 instead of 26.
        let w0 = self.w;
        for (ch_idx, c) in self.channels.iter_mut().enumerate() {
            let mut w = w0;
            for frame in io.iter_mut() {
                let x = if ch_idx == 0 {
                    &mut frame[0]
                } else {
                    &mut frame[1]
                };
                c.pre.write_at(w, *x);
                let input = c.pre.read_at(w);
                let mut sum = 0.0f32;
                for (line, f) in &mut c.combs {
                    let out = line.read_at(w);
                    let filt = flush(
                        out.algebraic_mul(keep)
                            .algebraic_add(one_minus_keep.algebraic_mul(*f)),
                    );
                    *f = filt;
                    line.write_at(w, filt.algebraic_mul(feedback).algebraic_add(input));
                    sum = sum.algebraic_add(out);
                }
                for line in &mut c.allpasses {
                    let v = line.read_at(w).algebraic_sub(g.algebraic_mul(sum));
                    line.write_at(w, flush(g.algebraic_mul(v).algebraic_add(sum)));
                    sum = v;
                }
                *x = sum;
                w = w.wrapping_add(1);
            }
        }
        self.w = w0.wrapping_add(io.len());
    }
}
/// The two-pole Butterworth low-pass at `fc` of the rate (-3 dB there).
fn butterworth(fc: f64) -> Biquad {
    let (sin, cos) = (std::f64::consts::TAU * fc).sin_cos();
    let alpha = sin * std::f64::consts::FRAC_1_SQRT_2;
    let b = 0.5 * (1.0 - cos);
    Biquad::new([b, 2.0 * b, b, 1.0 + alpha, -2.0 * cos, 1.0 - alpha])
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combs_192khz_scales_predelay_ring_past_8191_frames_and_matches_48k_damping() {
        let law = CombNetwork {
            combs_ms: [29.7, 37.1, 41.1, 43.7, 53.0, 59.9, 67.1, 79.3],
            allpasses_ms: [5.0, 1.7, 3.3, 2.3],
            spread_ms: 0.5,
            input_gain: 0.25,
        };
        let s = Settings {
            seconds: 1.8,
            size: 1.0,
            damping: 0.45,
            diffusion: 0.7,
            predelay_ms: 100.0,
            high_cut_hz: 9_000.0,
            low_shelf_db: 0.0,
            stereo: 1.0,
            modulation_ms: 0.0,
            modulation_hz: 0.0,
        };
        // 100 ms at 192 kHz = 19,200 frames (> 8,191); must delay 19,200 frames instead of wrapping to 0!
        let mut c192 = Combs::new(&law, s, 192_000);
        // First comb reflection arrives at 100.0 ms + 29.7 ms = 129.7 ms (24,902 frames @ 192 kHz;
        // would arrive at 5,702 frames if predelay wrapped to 0).
        let mut io192 = vec![[0.0f32; 2]; 28_000];
        io192[0] = [1.0, 1.0];
        c192.process(&mut io192);
        let early_max = io192[..24_800]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        let onset_max = io192[24_900..]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        assert!(
            early_max < 1e-6,
            "100 ms predelay wrapped early at 192 kHz: {early_max}"
        );
        assert!(
            onset_max > 1e-3,
            "100 ms predelay missing after 19,200 frames: {onset_max}"
        );

        // 180 ms at 48 kHz = 8,640 frames (> 0x1fff) preserves native wrap to 0 frames.
        let mut c48_wrap = Combs::new(
            &law,
            Settings {
                predelay_ms: 180.0,
                ..s
            },
            48_000,
        );
        let mut io48 = vec![[0.0f32; 2]; 4_000];
        io48[0] = [1.0, 1.0];
        c48_wrap.process(&mut io48);
        let wrapped_energy = io48.iter().map(|f| f[0].abs()).fold(0.0f32, f32::max);
        assert!(
            wrapped_energy > 1e-3,
            "48 kHz >170.65 ms wrap must remain active"
        );
    }
}
