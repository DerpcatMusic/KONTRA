//! A transient shaper: a tenth-root level detector, six envelope followers
//! that split the level into an attack part and a sustain part, a gain in
//! dB from each, a 5 Hz DC blocker and an optional clip. The followers'
//! rates and thresholds are the shape: no standard design fixes them, so
//! they are kept as measured (their source is in the translator's law).

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// dB per unit of the attack envelope; negative softens onsets.
    pub attack: f32,
    /// dB per unit of the sustain envelope; negative shortens tails.
    pub sustain: f32,
    pub gain_db: f32,
    /// Clip the output just inside full scale.
    pub clip: bool,
}

/// Follower rates in units per second: attack up/down, slow up/down, peak
/// release, level release, mid up, sustain up/down.
const RATES: [f32; 9] = [
    58_741.273,
    10.502_227,
    102.385_086,
    10.502_227,
    86.308_92,
    13.862_939,
    1_386.294,
    5_776.225_6,
    0.407_733_5,
];
/// The followers' state after a reset.
const START: [f32; 6] = [0.262, 0.425, 0.0, 0.403, 0.403, 0.63];
/// Detector and output DC blocker corner, and the attack part's, rad/s.
const DC_RAD: f32 = std::f32::consts::PI * 10.0;
const ATTACK_RAD: f32 = std::f32::consts::PI * 4.0;

/// A first-order high-pass `[b0, b1, a1]` at `w` rad/s.
fn high_pass(w: f32, rate: f32) -> [f32; 3] {
    let t = (w / rate).tan();
    let b = 1.0 / (t + 1.0);
    [b, -b, (t - 1.0) * b]
}

#[derive(Clone)]
pub struct Transient {
    s: Settings,
    k: [f32; 9],
    dc: [f32; 3],
    sub: [f32; 3],
    e: [f32; 6],
    /// The attack part's high-pass input and output.
    attack_hp: [f32; 2],
    /// Detector and output high-pass input and output, per channel.
    detect: [[f32; 2]; 2],
    out: [[f32; 2]; 2],
}

impl Transient {
    #[must_use]
    pub fn new(s: Settings, rate: u32) -> Self {
        let rate = rate as f32;
        Self {
            s,
            k: RATES.map(|r| r / rate),
            dc: high_pass(DC_RAD, rate),
            sub: high_pass(ATTACK_RAD, rate),
            e: START,
            attack_hp: [0.0; 2],
            detect: [[0.0; 2]; 2],
            out: [[0.0; 2]; 2],
        }
    }

    /// Changes the settings while it plays.
    pub fn set(&mut self, s: Settings) {
        self.s = s;
    }

    /// Shapes `io` in place.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        if self.detect == [[0.0; 2]; 2]
            && self.out == [[0.0; 2]; 2]
            && self.attack_hp == [0.0; 2]
            && self.e == [0.0; 6]
            && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0)
        {
            return;
        }
        let s = self.s;
        let attack_coef = s.attack - s.sustain * 0.33;
        kontra_dsp_core::simd::transient_process_block(
            io,
            self.k,
            self.dc,
            self.sub,
            &mut self.e,
            &mut self.attack_hp,
            &mut self.detect,
            &mut self.out,
            attack_coef,
            s.sustain,
            s.gain_db,
            s.clip,
        );
        // The followers decay toward zero in silence; flush them too.
        self.flush_denormals();
    }

    /// Shapes `io` in place using an external sidechain `key` signal for
    /// transient detection (falls back to `io` past `key.len()`).
    pub fn process_sidechain(&mut self, io: &mut [[f32; 2]], key: &[[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        if self.detect == [[0.0; 2]; 2]
            && self.out == [[0.0; 2]; 2]
            && self.attack_hp == [0.0; 2]
            && self.e == [0.0; 6]
            && io.iter().all(|f| f[0] == 0.0 && f[1] == 0.0)
            && key.iter().all(|f| f[0] == 0.0 && f[1] == 0.0)
        {
            return;
        }
        #[inline(always)]
        fn step(env: f32, target: f32, up: f32, down: f32) -> f32 {
            let d = target - env;
            (if d > 0.0 { up } else { down }) * d + env
        }
        let s = self.s;
        let attack_coef = s.attack - s.sustain * 0.33;
        let [k1u, k1d, k2u, k2d, k3d, k4d, k5u, k6u, k6d] = self.k;
        let [c0, c1, c2] = self.dc;
        let [h0, h1, h2] = self.sub;
        let [mut e0, mut e1, mut e2, mut e3, mut e4, mut e5] = self.e;
        let [mut ah0, mut ah1] = self.attack_hp;
        let [[mut dl0, mut dl1], [mut dr0, mut dr1]] = self.detect;
        let [[mut ol0, mut ol1], [mut or0, mut or1]] = self.out;

        for (i, frame) in io.iter_mut().enumerate() {
            let det_in = key.get(i).copied().unwrap_or(*frame);
            let yl = det_in[0] * c0 + c1 * dl0 - c2 * dl1;
            dl0 = det_in[0];
            dl1 = yl;
            let yr = det_in[1] * c0 + c1 * dr0 - c2 * dr1;
            dr0 = det_in[1];
            dr1 = yr;
            let det = yl.abs().max(yr.abs());
            let l = if det > 0.0 {
                0.7 * kontra_dsp_core::math::fast_powf_pos_f32(det, 0.1)
            } else {
                0.0
            };

            e0 = step(e0, l, k1u, k1d);
            e1 = step(e1, l, k2u, k2d);
            let mut v = e0 - e1;
            if v > 0.0744 {
                v *= 1.1417;
            }
            let w = (v - 0.0504).clamp(0.0, 0.12);
            let y = h1 * ah0 + w * h0 - h2 * ah1;
            (ah0, ah1) = (w, y);
            let ya = y.abs();
            let d2 = ya - e2;
            e2 = if d2 <= 0.0 { d2 * k3d + e2 } else { ya };
            let d3 = l - e3;
            e3 = if d3 <= 0.0 { d3 * k4d + e3 } else { l };
            e4 = step(e4, l, k5u, k4d);
            let held = (e3 - e4 - 0.04).clamp(0.0, 10_000.0);
            e5 = step(e5, l, k6u, k6d);
            let sus = (e5 - e4 - held).clamp(0.0, 10_000.0);
            let db = sus * s.sustain + e2 * attack_coef + s.gain_db;
            let g = kontra_dsp_core::math::db_to_gain_f32(db);

            let ul = frame[0] * g;
            let out_l = ul * c0 + c1 * ol0 - c2 * ol1;
            ol0 = ul;
            ol1 = out_l;
            let ur = frame[1] * g;
            let out_r = ur * c0 + c1 * or0 - c2 * or1;
            or0 = ur;
            or1 = out_r;
            *frame = if s.clip {
                [out_l.clamp(-0.9999, 0.9999), out_r.clamp(-0.9999, 0.9999)]
            } else {
                [out_l, out_r]
            };
        }

        self.e = [e0, e1, e2, e3, e4, e5];
        self.attack_hp = [ah0, ah1];
        self.detect = [[dl0, dl1], [dr0, dr1]];
        self.out = [[ol0, ol1], [or0, or1]];
        self.flush_denormals();
    }

    fn flush_denormals(&mut self) {
        for v in self
            .attack_hp
            .iter_mut()
            .chain(self.detect.iter_mut().flatten())
            .chain(self.e.iter_mut())
            .chain(self.out.iter_mut().flatten())
        {
            if v.abs() < 1e-20 {
                *v = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn burst_signal(len: usize, onset: usize, decay_len: usize) -> Vec<[f32; 2]> {
        (0..len)
            .map(|i| {
                let env = if i >= onset && i < onset + decay_len {
                    let t = (i - onset) as f32 / decay_len as f32;
                    0.8 * (1.0 - t)
                } else {
                    0.0
                };
                let s = env * ((i as f32 * 0.25).sin());
                [s, s]
            })
            .collect()
    }

    fn steady_tone(len: usize, amp: f32) -> Vec<[f32; 2]> {
        (0..len)
            .map(|i| {
                let s = amp * ((i as f32 * 0.13).sin());
                [s, s]
            })
            .collect()
    }

    #[test]
    fn self_sidechain_matches_internal_process() {
        let s = Settings {
            attack: 60.0,
            sustain: -40.0,
            gain_db: 1.5,
            clip: false,
        };
        let mut a = Transient::new(s, 48_000);
        let mut b = Transient::new(s, 48_000);
        let src = burst_signal(2048, 256, 1024);
        let mut out_a = src.clone();
        let mut out_b = src.clone();
        a.process(&mut out_a);
        b.process_sidechain(&mut out_b, &src);
        let max_err = out_a
            .iter()
            .zip(&out_b)
            .map(|(x, y)| (x[0] - y[0]).abs().max((x[1] - y[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(
            max_err < 1e-3,
            "self-sidechain diverged from process(): max_err={max_err}"
        );
    }

    #[test]
    fn external_sidechain_key_boosts_and_ducks_steady_main() {
        let len = 4096;
        let onset = 1024;
        let main = steady_tone(len, 0.25);
        let silent_key = vec![[0.0f32; 2]; len];
        let burst_key = burst_signal(len, onset, 1200);

        let boost_settings = Settings {
            attack: 120.0,
            sustain: 0.0,
            gain_db: 0.0,
            clip: false,
        };
        let mut t_silent = Transient::new(boost_settings, 48_000);
        let mut t_burst = Transient::new(boost_settings, 48_000);
        let mut out_silent = main.clone();
        let mut out_burst = main.clone();
        t_silent.process_sidechain(&mut out_silent, &silent_key);
        t_burst.process_sidechain(&mut out_burst, &burst_key);

        let peak_window = |buf: &[[f32; 2]]| -> f32 {
            buf.get(onset..onset + 512)
                .unwrap_or_default()
                .iter()
                .map(|f| f[0].abs())
                .fold(0.0f32, f32::max)
        };
        let p_silent = peak_window(&out_silent);
        let p_boost = peak_window(&out_burst);
        assert!(
            p_boost > p_silent * 1.4,
            "positive attack with external key burst must boost main: silent={p_silent}, boost={p_boost}"
        );

        let duck_settings = Settings {
            attack: -120.0,
            sustain: 0.0,
            gain_db: 0.0,
            clip: false,
        };
        let mut t_duck = Transient::new(duck_settings, 48_000);
        let mut out_duck = main;
        t_duck.process_sidechain(&mut out_duck, &burst_key);
        let p_duck = peak_window(&out_duck);
        assert!(
            p_duck < p_silent * 0.75,
            "negative attack with external key burst must duck main: silent={p_silent}, duck={p_duck}"
        );
    }

    #[test]
    fn sidechain_is_block_size_invariant_and_finite() {
        let s = Settings {
            attack: -80.0,
            sustain: 50.0,
            gain_db: 0.0,
            clip: true,
        };
        let main = steady_tone(512, 0.3);
        let key = burst_signal(512, 64, 256);
        let mut reference = main.clone();
        Transient::new(s, 48_000).process_sidechain(&mut reference, &key);
        assert!(
            reference
                .iter()
                .all(|f| f[0].is_finite() && f[1].is_finite())
        );
        for block in [1usize, 7, 64, 256] {
            let mut proc = Transient::new(s, 48_000);
            let mut out = main.clone();
            let mut pos = 0;
            while pos < out.len() {
                let end = (pos + block).min(out.len());
                if let (Some(io_s), Some(k_s)) = (out.get_mut(pos..end), key.get(pos..end)) {
                    proc.process_sidechain(io_s, k_s);
                }
                pos = end;
            }
            assert_eq!(out, reference, "block size {block} diverged");
        }
    }
}
