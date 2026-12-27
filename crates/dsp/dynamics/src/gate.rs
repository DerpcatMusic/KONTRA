//! Frequency-selective Noise Gate & Downward Expander (`SD3 Frequency Gate 3/28`, classic gate).

use kontra_dsp_core::math::{db_to_gain_f32, gain_to_db_f32};
use kontra_dsp_core::{Biquad, Smoother, flush_f32, high_pass, low_pass};

const SMOOTH_TAU_S: f32 = 0.002;
const FLOOR_GAIN: f32 = 1e-5; // -100 dB hard silence floor

/// Parameters for [`Gate`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GateSettings {
    /// Gate opening threshold in dB (`-80.0..=0.0`).
    pub threshold_db: f32,
    /// Lower expander floor threshold in dB (`-80.0..=0.0`).
    /// When `< threshold_db`, signals between `exp_threshold_db` and `threshold_db`
    /// expand downward by `ratio`; below `exp_threshold_db` (or when `>= threshold_db`)
    /// gain drops smoothly toward `range_db`.
    pub exp_threshold_db: f32,
    /// Downward expansion ratio (`1.0..=100.0`; `>= 50.0` acts as a hard gate).
    pub ratio: f32,
    /// Maximum gate attenuation floor in dB (`-100.0..=0.0`, default `-80.0`).
    pub range_db: f32,
    /// Closing hysteresis below `threshold_db` in dB (`0.0..=12.0`).
    pub hysteresis_db: f32,
    /// Envelope attack time in milliseconds (`0.05..=500.0`).
    pub attack_ms: f32,
    /// Minimum open hold time before release begins, in milliseconds (`0.0..=2000.0`).
    pub hold_ms: f32,
    /// Envelope release time in milliseconds (`1.0..=5000.0`).
    pub release_ms: f32,
    /// Optional sidechain high-pass cutoff in Hz (`20.0..=10_000.0`).
    pub sc_hpf_hz: Option<f32>,
    /// Optional sidechain low-pass cutoff in Hz (`100.0..=20_000.0`).
    pub sc_lpf_hz: Option<f32>,
    /// Stereo detector linking (`true` = shared max level across L/R).
    pub link: bool,
    /// Dry/wet mix (`0.0..=1.0`).
    pub mix: f32,
}

impl Default for GateSettings {
    fn default() -> Self {
        Self {
            threshold_db: -36.0,
            exp_threshold_db: -60.0,
            ratio: 20.0,
            range_db: -80.0,
            hysteresis_db: 3.0,
            attack_ms: 1.0,
            hold_ms: 40.0,
            release_ms: 150.0,
            sc_hpf_hz: None,
            sc_lpf_hz: None,
            link: true,
            mix: 1.0,
        }
    }
}

/// Converts SD3's normalized `0.1..=1.0` Frequency Gate ratio knob into a standard `1.0..=100.0` ratio.
#[must_use]
pub fn sd3_gate_ratio(norm: f32) -> f32 {
    let n = norm.clamp(0.0, 1.0);
    if n >= 0.99 {
        100.0
    } else {
        1.0 / (1.0 - n).max(0.01)
    }
}

#[inline]
fn time_coeff(ms: f32, rate: f32) -> f32 {
    let frames = ms.max(0.05) * 0.001 * rate;
    if frames < 1.0 {
        1.0
    } else {
        1.0 - (-1.0 / frames).exp()
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ChannelState {
    open: bool,
    hold_left: usize,
    gain: f32,
}

/// Stereo noise gate and frequency-keyed downward expander with hysteresis and hold.
#[derive(Clone, Debug)]
pub struct Gate {
    s: GateSettings,
    rate: u32,
    sc_hpf: Biquad,
    sc_lpf: Biquad,
    has_hpf: bool,
    has_lpf: bool,
    att_c: f32,
    rel_c: f32,
    hold_frames: usize,
    mix: Smoother,
    ch: [ChannelState; 2],
    last_gain: [f32; 2],
}

impl Gate {
    /// Creates a new [`Gate`] initialized to `s` at `rate` Hz.
    #[must_use]
    pub fn new(s: GateSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        let mut g = Self {
            s,
            rate,
            sc_hpf: high_pass(20.0, 0.707, rate),
            sc_lpf: low_pass(20_000.0, 0.707, rate),
            has_hpf: false,
            has_lpf: false,
            att_c: 1.0,
            rel_c: 1.0,
            hold_frames: 0,
            mix: Smoother::new(s.mix.clamp(0.0, 1.0), SMOOTH_TAU_S, rate_f),
            ch: [ChannelState {
                open: false,
                hold_left: 0,
                gain: 1.0,
            }; 2],
            last_gain: [1.0; 2],
        };
        g.set(s, rate);
        g.mix.snap(s.mix.clamp(0.0, 1.0));
        g
    }

    /// Updates all gate settings at `rate` Hz without clearing envelope state.
    pub fn set(&mut self, s: GateSettings, rate: u32) {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        if rate != self.rate {
            self.rate = rate;
            self.mix.set_tau(SMOOTH_TAU_S, rate_f);
        }
        self.s = GateSettings {
            ratio: s.ratio.max(1.0),
            range_db: s.range_db.clamp(-100.0, 0.0),
            hysteresis_db: s.hysteresis_db.clamp(0.0, 24.0),
            mix: s.mix.clamp(0.0, 1.0),
            ..s
        };
        self.has_hpf = s.sc_hpf_hz.is_some_and(|hz| hz > 10.0);
        self.has_lpf = s.sc_lpf_hz.is_some_and(|hz| hz < 0.48 * rate_f);
        if let Some(hz) = s.sc_hpf_hz {
            self.sc_hpf
                .retune(&high_pass(hz.clamp(10.0, 0.48 * rate_f), 0.707, rate));
        }
        if let Some(hz) = s.sc_lpf_hz {
            self.sc_lpf
                .retune(&low_pass(hz.clamp(20.0, 0.48 * rate_f), 0.707, rate));
        }
        self.att_c = time_coeff(s.attack_ms, rate_f);
        self.rel_c = time_coeff(s.release_ms, rate_f);
        self.hold_frames = (s.hold_ms.clamp(0.0, 5000.0) * 0.001 * rate_f).round() as usize;
    }

    /// Sets open threshold in dB.
    pub fn set_threshold_db(&mut self, db: f32) {
        self.s.threshold_db = db;
    }

    /// Sets expander floor threshold in dB.
    pub fn set_exp_threshold_db(&mut self, db: f32) {
        self.s.exp_threshold_db = db;
    }

    /// Sets sidechain bandpass cutoffs in Hz (`None` disables the respective filter).
    pub fn set_sidechain_filters(&mut self, hpf_hz: Option<f32>, lpf_hz: Option<f32>, rate: u32) {
        let mut next = self.s;
        next.sc_hpf_hz = hpf_hz;
        next.sc_lpf_hz = lpf_hz;
        self.set(next, rate);
    }

    /// Current linear gate gain `[L, R]` (for metering/testing).
    #[must_use]
    pub fn current_gain(&self) -> [f32; 2] {
        self.last_gain
    }

    /// Current gate attenuation in signed dB (`<= 0.0`, `0.0` when fully open; zero-alloc).
    #[inline]
    #[must_use]
    pub fn gain_reduction_db(&self) -> f32 {
        let g = self.last_gain[0].min(self.last_gain[1]);
        if !g.is_finite() || g >= 1.0 {
            0.0
        } else {
            gain_to_db_f32(g.max(FLOOR_GAIN)).min(0.0)
        }
    }

    /// Clears sidechain filters and gate state.
    pub fn reset(&mut self) {
        self.sc_hpf.reset();
        self.sc_lpf.reset();
        self.ch = [ChannelState {
            open: false,
            hold_left: 0,
            gain: 1.0,
        }; 2];
        self.last_gain = [1.0; 2];
        self.mix.snap(self.s.mix);
    }

    /// Gates `io` in place using `io` itself as the detector signal.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        self.process_inner(io, None);
    }

    /// Gates `io` in place using an external sidechain `key` signal.
    pub fn process_sidechain(&mut self, io: &mut [[f32; 2]], key: &[[f32; 2]]) {
        self.process_inner(io, Some(key));
    }

    fn target_gain(&self, st: &mut ChannelState, abs_level: f32) -> f32 {
        let level_db = gain_to_db_f32(abs_level.max(FLOOR_GAIN));
        let open_thr = self.s.threshold_db;
        let close_thr = open_thr - self.s.hysteresis_db;

        if st.open {
            if level_db >= close_thr {
                st.hold_left = self.hold_frames;
                return 1.0;
            }
            if st.hold_left > 0 {
                st.hold_left -= 1;
                return 1.0;
            }
            st.open = false;
        } else if level_db >= open_thr {
            st.open = true;
            st.hold_left = self.hold_frames;
            return 1.0;
        }

        let range = self.s.range_db;
        let atten_db = if self.s.exp_threshold_db < open_thr && level_db >= self.s.exp_threshold_db
        {
            let under = level_db - open_thr;
            let slope = (self.s.ratio - 1.0).max(0.0);
            (under * slope).max(range)
        } else {
            range
        };
        if atten_db <= -99.0 {
            0.0
        } else {
            db_to_gain_f32(atten_db)
        }
    }

    fn process_inner(&mut self, io: &mut [[f32; 2]], sidechain: Option<&[[f32; 2]]>) {
        if io.is_empty() {
            return;
        }
        const CHUNK: usize = 64;
        let mut det = [[0.0f32; 2]; CHUNK];
        let mix_tgt = self.s.mix;
        let link = self.s.link;
        let att_c = self.att_c;
        let rel_c = self.rel_c;

        for (blk_idx, chunk) in io.chunks_mut(CHUNK).enumerate() {
            let n = chunk.len();
            let Some(det_s) = det.get_mut(..n) else {
                continue;
            };
            let base = blk_idx * CHUNK;
            for (i, (d, &audio)) in det_s.iter_mut().zip(chunk.iter()).enumerate() {
                *d = sidechain
                    .and_then(|sc| sc.get(base + i).copied())
                    .unwrap_or(audio);
            }
            if self.has_hpf {
                self.sc_hpf.process(det_s);
            }
            if self.has_lpf {
                self.sc_lpf.process(det_s);
            }

            for (frame, d) in chunk.iter_mut().zip(det_s.iter()) {
                let mix = self.mix.tick(mix_tgt);
                let (gl, gr) = if link {
                    let peak = d[0].abs().max(d[1].abs());
                    let tgt = {
                        let mut st = self.ch[0];
                        let t = self.target_gain(&mut st, peak);
                        self.ch[0] = st;
                        t
                    };
                    let c = if tgt > self.ch[0].gain { att_c } else { rel_c };
                    let g = flush_f32(self.ch[0].gain + (tgt - self.ch[0].gain) * c);
                    self.ch[0].gain = g;
                    self.ch[1] = self.ch[0];
                    (g, g)
                } else {
                    let mut out = [0.0f32; 2];
                    for ch_idx in 0..2 {
                        let peak = d.get(ch_idx).copied().unwrap_or(0.0).abs();
                        if let Some(mut st) = self.ch.get(ch_idx).copied() {
                            let tgt = self.target_gain(&mut st, peak);
                            let c = if tgt > st.gain { att_c } else { rel_c };
                            st.gain = flush_f32(st.gain + (tgt - st.gain) * c);
                            if let Some(dst_st) = self.ch.get_mut(ch_idx) {
                                *dst_st = st;
                            }
                            if let Some(dst_g) = out.get_mut(ch_idx) {
                                *dst_g = st.gain;
                            }
                        }
                    }
                    (out[0], out[1])
                };
                self.last_gain = [gl, gr];
                let inv = 1.0 - mix;
                frame[0] = flush_f32(frame[0] * (inv + mix * gl));
                frame[1] = flush_f32(frame[1] * (inv + mix * gr));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    #[test]
    fn frequency_gate_attenuates_quiet_holds_open_and_filters_sidechain() {
        let mut g = Gate::new(
            GateSettings {
                threshold_db: -20.0,
                exp_threshold_db: -20.0,
                ratio: 100.0,
                range_db: -60.0,
                hysteresis_db: 2.0,
                attack_ms: 0.5,
                hold_ms: 25.0,
                release_ms: 20.0,
                sc_hpf_hz: Some(800.0),
                sc_lpf_hz: None,
                link: true,
                mix: 1.0,
            },
            48_000,
        );

        // 100 Hz tone at -10 dBFS is blocked by 800 Hz sidechain HPF -> gate stays closed!
        let mut low_kick: Vec<[f32; 2]> = (0..12_000)
            .map(|i| [0.3 * (std::f64::consts::TAU * 100.0 * i as f64 / 48_000.0).sin() as f32; 2])
            .collect();
        g.process(&mut low_kick);
        let low_tail_peak = low_kick[10_000..]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        assert!(
            low_tail_peak < 0.005,
            "sidechain HPF should gate 100 Hz: {low_tail_peak}"
        );

        // 2 kHz tone opens the gate cleanly and stays open during hold window.
        g.reset();
        let mut hi: Vec<[f32; 2]> = (0..8000)
            .map(|i| {
                let amp = if i < 2400 { 0.4 } else { 0.01 };
                [amp * (std::f64::consts::TAU * 2000.0 * i as f64 / 48_000.0).sin() as f32; 2]
            })
            .collect();
        g.process(&mut hi);
        // Right at frame 2450 (inside 25ms=1200-sample hold), signal is unattenuated (~0.01).
        let during_hold = hi[2450..2600]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        // Far after hold+release (frames 7000..8000), signal is deeply attenuated.
        let after_rel = hi[7000..8000]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        assert!(during_hold > 0.008, "during_hold={during_hold}");
        assert!(after_rel < 0.001, "after_rel={after_rel}");
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "Gate",
            || Gate::new(GateSettings::default(), 48_000),
            512,
            1e-6,
        );
    }
}
