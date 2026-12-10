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
        for v in self
            .attack_hp
            .iter_mut()
            .chain(self.detect.iter_mut().flatten())
            .chain(self.e.iter_mut())
        {
            if v.abs() < 1e-20 {
                *v = 0.0;
            }
        }
        for v in self.out.iter_mut().flatten() {
            if v.abs() < 1e-20 {
                *v = 0.0;
            }
        }
    }
}
