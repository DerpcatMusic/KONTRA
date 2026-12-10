//! A 0 dB high-pass and low-pass in an EQ insert are heard: a broadband
//! multitone rendered through the processor the rack builds rolls off
//! below the high-pass and above the low-pass, against the bypassed render.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use std::f64::consts::TAU;

use kontra_effects::processors::{Dsp, Responses, apply, processor};
use kontra_effects::{MAX_SPAN, matrix, summed};
use kontra_ir as ir;

const RATE: u32 = 48_000;
const FRAMES: usize = RATE as usize;

fn render(e: &ir::Effect, signal: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut dsp = processor(Some(e), RATE, &Responses(&[], &[]));
    let mut out = signal.to_vec();
    for span in out.chunks_mut(MAX_SPAN as usize) {
        match &mut dsp {
            Dsp::None => apply(matrix::matrix(e), span),
            Dsp::Eq(stages) => summed::run(stages, span),
            Dsp::Bells(eq) => eq.process(span),
            Dsp::Filter(svf) => svf.process(span),
            Dsp::Wet(..) => panic!("an EQ is not a wet unit"),
        }
    }
    out
}

/// One tone's amplitude in the left channel (Goertzel), on the second half
/// so the filters have settled.
fn amplitude(x: &[[f32; 2]], hz: f64) -> f64 {
    let tail = &x[x.len() / 2..];
    let w = TAU * hz / f64::from(RATE);
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for f in tail {
        let s0 = f64::from(f[0]) + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2;
    2.0 * power.sqrt() / tail.len() as f64
}

#[test]
fn zero_gain_pass_bands_roll_off_outside_their_cutoffs() {
    let (hp, lp) = (300.0f32, 2_800.0f32);
    let q = std::f32::consts::FRAC_1_SQRT_2;
    let pass = |shape, hz| ir::Bell {
        shape,
        hz,
        q,
        gain_db: 0.0,
    };
    let effect = ir::Effect {
        kind: ir::EffectKind::Eq([
            pass(ir::Shape::HighPass, hp),
            pass(ir::Shape::LowPass, lp),
            ir::Bell::FLAT,
            ir::Bell::FLAT,
        ]),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    // Tones an octave apart from two octaves under the high-pass to two
    // over the low-pass; each lands on a whole number of cycles.
    let (lo, hi) = (f64::from(hp) / 4.0, f64::from(lp) * 4.0);
    let tones: Vec<f64> = (0..)
        .map(|k| (lo * 2f64.powi(k)).round())
        .take_while(|&f| f <= hi)
        .collect();
    let scale = 1.0 / tones.len() as f64;
    let signal: Vec<[f32; 2]> = (0..FRAMES)
        .map(|n| {
            let t = n as f64 / f64::from(RATE);
            let v: f64 = tones
                .iter()
                .enumerate()
                .map(|(k, f)| (TAU * f * t + k as f64).sin())
                .sum();
            [(v * scale) as f32; 2]
        })
        .collect();

    // The rack passes a bypassed slot's input through untouched.
    let dry = &signal;
    let wet = render(&effect, &signal);
    for &f in &tones {
        let gain = amplitude(&wet, f) / amplitude(dry, f);
        // A second-order section falls as (f/fc)² past its cutoff; allow
        // twice that (6 dB) for the other section and the knee.
        let (fh, fl) = (f64::from(hp), f64::from(lp));
        if f <= fh / 2.0 {
            let most = 2.0 * (f / fh).powi(2);
            assert!(
                gain < most,
                "{f} Hz under the high-pass: gain {gain}, at most {most}"
            );
        } else if f >= fl * 2.0 {
            let most = 2.0 * (fl / f).powi(2);
            assert!(
                gain < most,
                "{f} Hz over the low-pass: gain {gain}, at most {most}"
            );
        } else if f >= fh * 2.0 && f <= fl / 2.0 {
            assert!(
                gain > 0.5 && gain < 2.0,
                "{f} Hz in the passband: gain {gain}"
            );
        }
    }
}
