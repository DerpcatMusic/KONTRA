//! Wavetable modulation oscillator waveforms 1..=8 (`$NI_WT_MOD_WAVE_TRIANGLE`,
//! `TX2`..`TX8`), synthesized analytically at compile time into 512-step `i16`
//! single-cycle lookup tables scaled to `1/32767` of full scale:
//!
//! - Wave 1 (`TRIANGLE`): 4-harmonic band-limited triangle normalized to `1/√2`
//!   (−3 dB peak relative to the unit sine).
//! - Wave 2 (`TX2`): bipolar raised-cosine (`±sin²(2πp)` over each half-cycle).
//! - Wave 3 (`TX3`): positive half-wave rectified sine (`sin(2πp)` on `[0, ½)`,
//!   silent on `[½, 1)`).
//! - Wave 4 (`TX4`): unipolar half-cycle raised-cosine (`sin²(2πp)` on `[0, ½)`).
//! - Wave 5 (`TX5`): double-frequency sine on `[0, ½)`, silent on `[½, 1)`.
//! - Wave 6 (`TX6`): double-frequency bipolar raised-cosine on `[0, ½)`, silent
//!   on `[½, 1)`.
//! - Wave 7 (`TX7`): full-wave rectified double-frequency sine (`|sin(4πp)|`) on
//!   `[0, ½)`, silent on `[½, 1)`.
//! - Wave 8 (`TX8`): double-frequency unipolar raised-cosine (`sin²(4πp)`) on
//!   `[0, ½)`, silent on `[½, 1)`.

use std::f64::consts::{FRAC_1_SQRT_2, TAU};

pub const STEPS: usize = 512;

/// Compile-time `sin(2π·t)` for `t >= 0.0`, accurate to `< 1e-11` via quarter-wave
/// symmetry and a 15th-order Maclaurin polynomial on `[0, π/2]`.
const fn sin_turns(t: f64) -> f64 {
    let mut u = t - (t as i64 as f64);
    if u < 0.0 {
        u += 1.0;
    }
    let sign = if u >= 0.5 {
        u -= 0.5;
        -1.0
    } else {
        1.0
    };
    if u > 0.25 {
        u = 0.5 - u;
    }
    let x = u * TAU;
    let x2 = x * x;
    let s = x
        * (1.0
            - x2 / 6.0
                * (1.0
                    - x2 / 20.0
                        * (1.0
                            - x2 / 42.0
                                * (1.0
                                    - x2 / 72.0
                                        * (1.0
                                            - x2 / 110.0
                                                * (1.0 - x2 / 156.0 * (1.0 - x2 / 210.0)))))));
    sign * s
}

#[allow(clippy::cast_possible_truncation)]
const fn quantize(v: f64) -> i16 {
    let clamped = if v > 1.0 {
        1.0
    } else if v < -1.0 {
        -1.0
    } else {
        v
    };
    let scaled = clamped * 32_767.0;
    if scaled >= 0.0 {
        (scaled + 0.5) as i16
    } else {
        (scaled - 0.5) as i16
    }
}

const fn eval_wave(wave: usize, p: f64) -> f64 {
    const TRI_NORM: f64 = FRAC_1_SQRT_2 / (1.0 + 1.0 / 9.0 + 1.0 / 25.0 + 1.0 / 49.0);
    match wave {
        // Wave 1: rounded/band-limited triangle, peak 1/sqrt(2) (~0.7071).
        0 => {
            let s = sin_turns(p) - sin_turns(3.0 * p) / 9.0 + sin_turns(5.0 * p) / 25.0
                - sin_turns(7.0 * p) / 49.0;
            s * TRI_NORM
        }
        // Wave 2 (TX2): bipolar sin^2(2*pi*p).
        1 => {
            let s = sin_turns(p);
            let s2 = s * s;
            if p < 0.5 { s2 } else { -s2 }
        }
        // Wave 3 (TX3): half-wave rectified sine.
        2 => {
            if p < 0.5 {
                sin_turns(p)
            } else {
                0.0
            }
        }
        // Wave 4 (TX4): unipolar half-cycle sin^2(2*pi*p).
        3 => {
            if p < 0.5 {
                let s = sin_turns(p);
                s * s
            } else {
                0.0
            }
        }
        // Wave 5 (TX5): double-frequency sine in first half-cycle.
        4 => {
            if p < 0.5 {
                sin_turns(2.0 * p)
            } else {
                0.0
            }
        }
        // Wave 6 (TX6): double-frequency bipolar sin^2(4*pi*p) in first half-cycle.
        5 => {
            if p < 0.25 {
                let s = sin_turns(2.0 * p);
                s * s
            } else if p < 0.5 {
                let s = sin_turns(2.0 * p);
                -(s * s)
            } else {
                0.0
            }
        }
        // Wave 7 (TX7): full-wave rectified double-frequency sine in first half-cycle.
        6 => {
            if p < 0.5 {
                let s = sin_turns(2.0 * p);
                if s < 0.0 { -s } else { s }
            } else {
                0.0
            }
        }
        // Wave 8 (TX8): double-frequency unipolar sin^2(4*pi*p) in first half-cycle.
        _ => {
            if p < 0.5 {
                let s = sin_turns(2.0 * p);
                s * s
            } else {
                0.0
            }
        }
    }
}

#[allow(clippy::cast_precision_loss, clippy::indexing_slicing)]
const fn build_waves() -> [[i16; STEPS]; 8] {
    let mut waves = [[0i16; STEPS]; 8];
    let mut w = 0;
    while w < 8 {
        let mut i = 0;
        while i < STEPS {
            let p = i as f64 / STEPS as f64;
            waves[w][i] = quantize(eval_wave(w, p));
            i += 1;
        }
        w += 1;
    }
    waves
}

pub const WAVES: [[i16; STEPS]; 8] = build_waves();
