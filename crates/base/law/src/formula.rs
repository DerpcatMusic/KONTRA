//! Closed forms that no point list reproduces exactly.

use crate::real::Real;

/// Names a closed form. Add a variant, its arm in [`FormulaId::eval`] and a test when a law
/// needs one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormulaId {
    AttackShape,
    FlexShape,
    FeedbackKnee,
    LogRatio,
    RaumPredelayMs,
    RaumHighCutHz,
    BassProGainDb,
    BassProMasterDb,
    BassProMidDb,
    BassProGeqDb,
    BassProGeqVolumeDb,
    PsycheDetuneCents,
    PsychePitchSemitones,
    RaumDecayMs,
    RaumRateHz,
    ChoralRateHz,
    TwinDelayTimeMs,
    FreakCarrierHz,
    FreakBandPassHz,
    BiteFrequencyHz,
    BiteBits,
    FlairRateHz,
    PhasisRateHz,
    BusCompThresholdDb,
    BusCompMakeupDb,
    SolidEqHfHz,
    SolidEqHmfHz,
    SolidEqLmfHz,
    SolidEqLfHz,
    SolidEqQ,
    FlairPitchNote,
    PhasisNotches,
    AttackCurvePercent,
    StereoTuneDriftPercent,
    TransStretchKey,
    EppTremoloRateHz,
    LofiNoiseDb,
    TransLimReleaseMs,
    TmGrainMs,
    SliceAttackMs,
    SliceReleaseMs,
    EnvelopeOrder,
    FormantShiftPercent,
    SolidEqHpHz,
    SolidEqLpHz,
    SimpleFilterCutoffHz,
    PhasisCenterHz,
    FreakFrequencyHz,
    RotatorMixDb,
    RotatorFast,
    LegacyCutoffHz,
    LegacyHp1CutoffHz,
}

impl FormulaId {
    /// Evaluates the closed form at `x` in its own source units.
    #[must_use]
    pub fn eval(self, x: f32) -> f32 {
        self.at(x)
    }

    pub(crate) fn at<T: Real>(self, x: T) -> T {
        let xf = x.to_f32();
        let y = match self {
            Self::AttackShape => attack_shape(x.to_f64()),
            Self::LogRatio => log_ratio(x.to_f64()),
            Self::FlexShape => flex_ratio(xf).ln(),
            Self::FeedbackKnee => feedback_knee(xf),
            Self::RaumPredelayMs => raum_predelay_ms(xf),
            Self::RaumHighCutHz => raum_high_cut_hz(xf),
            Self::BassProGainDb => bass_pro_db(xf, GAIN_TABLE),
            Self::BassProMasterDb => bass_pro_db(xf, MASTER_TABLE),
            Self::BassProMidDb => bass_pro_mid_db(xf),
            Self::BassProGeqDb => bass_pro_geq_db(xf),
            Self::BassProGeqVolumeDb => (22.0 - xf * 4.0) * xf - 10.0,
            Self::PsycheDetuneCents => stepped(xf, 101.0, 50),
            Self::PsychePitchSemitones => stepped(xf, 25.0, 12),
            Self::RaumDecayMs => (xf * 199.75 / ((1.0 - xf) * 75.0 + 1.0) + 0.25) * 1000.0,
            Self::RaumRateHz => xf / ((1.0 - xf) * 23.0 + 1.0) * 34.99 + 0.01,
            Self::ChoralRateHz => xf * xf * xf * 7.4 + 0.25,
            Self::TwinDelayTimeMs => xf * 2002.0 * xf - xf * 3.0 + 1.0,
            Self::FreakCarrierHz => exp_table(xf * 200.0 + 1_881.881_6),
            Self::FreakBandPassHz => exp_table(xf * 455.0 + 1_551.881_6),
            Self::BiteFrequencyHz => exp_table(xf * 527.078_1 + 1_598.631_3),
            Self::SimpleFilterCutoffHz => exp_table(xf * 799.085 + 1_281.881_6),
            Self::BiteBits => notched_steps(xf, -15.0, 16),
            Self::PhasisNotches => notched_steps(xf, -11.0, 12),
            Self::FlairRateHz => fast_exp2(xf * 11.5 - 16.25) * 440.0,
            Self::PhasisRateHz => fast_exp2((1.666_666_7 + 10.0) * xf - 15.75) * 440.0,
            Self::PhasisCenterHz => {
                fast_exp2(((120.0 - 30.0) * xf + 30.0 - 69.0) * 0.083_333_336) * 440.0
            }
            Self::BusCompThresholdDb => object(-20.0, 20.0, false, xf),
            Self::BusCompMakeupDb => object(-5.0, 20.0, false, xf),
            Self::SolidEqHfHz => object(1_500.0, 22_000.0, true, xf),
            Self::SolidEqHmfHz => object(600.0, 7_000.0, true, xf),
            Self::SolidEqLmfHz => object(f64::from(199.96_f32), 2_500.0, true, xf),
            Self::SolidEqLfHz => object(f64::from(40.02_f32), 600.0, true, xf),
            Self::SolidEqQ => object(f64::from(0.7_f32), 2.5, false, xf),
            Self::FlairPitchNote => ((xf * 97.0) as i32).clamp(0, 96) as f32,
            Self::StereoTuneDriftPercent => xf.clamp(0.0, 1.0) * 0.99 * 100.0 + 1.0,
            Self::EppTremoloRateHz => xf * xf * 19.99 + 0.01,
            Self::TransLimReleaseMs => 500f32.powf(xf),
            Self::TmGrainMs => exp_less_two(3.792_063_7, 0.832_909_1, xf),
            Self::SliceAttackMs => exp_less_two(2.747_896_2, 0.717_839_8, xf),
            Self::SliceReleaseMs => exp_less_two(3.360_375_4, 0.916_290_8, xf),
            Self::EnvelopeOrder => (if xf >= 0.25 {
                xf * 512.0
            } else {
                xf * 480.0 + 8.0
            })
            .clamp(8.0, 512.0),
            Self::FormantShiftPercent => {
                let v = xf * 2.0 - 1.0;
                (if v < 0.0 { v * 75.0 } else { v * 300.0 } + 100.0).clamp(25.0, 400.0)
            }
            Self::SolidEqHpHz => 10f64.powf(f64::from(xf * 1.301_030_1 + 1.477_121_2)) as f32,
            Self::SolidEqLpHz => 10f64.powf(f64::from(4.698_97 - xf * 1.221_848_5)) as f32,
            Self::LofiNoiseDb => {
                let c = xf.clamp(0.0, 1.0);
                cubic_db(c * c * c)
            }
            Self::RotatorMixDb => cubic_db((xf * xf * xf).clamp(0.0, 1.0)),
            Self::TransStretchKey => {
                if xf >= 0.5 {
                    (xf - 0.5) * 24.0
                } else {
                    xf * 120.0 - 60.0
                }
            }
            Self::AttackCurvePercent => {
                let c = (xf * 2.0 - 1.0).clamp(-1.0, 1.0);
                (((c * 0.5 + 0.5) * 2.0 - 1.0) * 100.0).trunc()
            }
            Self::FreakFrequencyHz => {
                let f = xf + xf - 1.0;
                f * 5000.0 * f * f
            }
            Self::RotatorFast => f32::from(u8::from(xf > 0.5)),
            Self::LegacyCutoffHz => legacy_cutoff_hz(xf),
            Self::LegacyHp1CutoffHz => legacy_cutoff_hz(xf) * 0.828_25,
        };
        T::of(y)
    }

    /// The input this closed form maps to `y`, where an inverse is known.
    pub(crate) fn inverse(self, y: f64) -> Option<f64> {
        match self {
            Self::AttackShape => Some(attack_curve(y)),
            _ => None,
        }
    }
}

fn notched_steps(x: f32, scale: f32, hi: i32) -> f32 {
    (2 - (x.clamp(0.0, 1.0) * scale) as i32).clamp(2, hi) as f32
}

fn cubic_db(v: f32) -> f32 {
    if v < 1e-9 {
        f32::NEG_INFINITY
    } else {
        v.ln() * 8.656_17
    }
}

const ATTACK_SPAN: f64 = 500_000.0;
const ATTACK_FLOOR: f64 = 20_000.0;

fn attack_shape(curve: f64) -> f32 {
    let c = curve.clamp(-1.0, 1.0);
    let b = f64::from(((1.0 - c.abs()) * ATTACK_SPAN.ln() - ATTACK_FLOOR.ln()).exp() as f32);
    let k = if c > 0.0 {
        (b / (1.0 + b)).ln()
    } else {
        ((1.0 + b) / b).ln()
    };
    k as f32
}

fn attack_curve(shape: f64) -> f64 {
    if shape == 0.0 {
        return 0.0;
    }
    let b = 1.0 / shape.abs().exp_m1();
    let c = (1.0 - (b.ln() + ATTACK_FLOOR.ln()) / ATTACK_SPAN.ln()).clamp(0.0, 1.0);
    -shape.signum() * c
}

fn raum_predelay_ms(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.5 {
        let t = 2.0 * x;
        80.0 * t * t
    } else {
        let t = 2.0 * x - 1.0;
        1920.0 * t * t + 80.0
    }
}

fn raum_high_cut_hz(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.95 {
        1000.0 + 23_324.1 * x * x
    } else {
        22_050.0 + 1_764_000.0 * (x - 0.95)
    }
}

struct LevelTable {
    scale: f32,
    offset: f32,
    floor: f32,
    norm: f32,
    db: f32,
}

const GAIN_TABLE: LevelTable = LevelTable {
    scale: 279.440_58,
    offset: 920.559_45,
    floor: 0.039_627_8,
    norm: 1.041_263,
    db: 0.0,
};

const MASTER_TABLE: LevelTable = LevelTable {
    scale: 312.427_34,
    offset: 887.572_63,
    floor: 0.027_070_733,
    norm: 1.027_823_9,
    db: 17.0,
};

/// Kontakt's exp table, `2^((i − 1200)/60)` per entry, read with linear interpolation.
fn exp_table(i: f32) -> f32 {
    let at = |j: i32| (f64::from(j - 1200) / 60.0).exp2() as f32;
    let j = i as i32;
    let frac = i - j as f32;
    frac * (at(j + 1) - at(j)) + at(j)
}

/// `2^y` as the reference's quartic: `2^round(y)` times a polynomial in the remainder.
fn fast_exp2(y: f32) -> f32 {
    let n = y.round_ties_even();
    let r = y - n;
    let p = (r * 0.056_570_42 + 0.240_424_28) * (r * r) + r * 0.692_987_6 + 1.0;
    let p = p + r * r * (r * r) * 0.009_428_403;
    p * f32::from_bits(((n as i32 + 127) as u32) << 23)
}

fn bass_pro_db(x: f32, t: LevelTable) -> f32 {
    let v = (exp_table(x * t.scale + t.offset) - t.floor) * t.norm;
    if f64::from(v) < 1e-5 {
        return f32::NEG_INFINITY;
    }
    v.ln() * 8.685_889 + t.db
}

fn bass_pro_mid_db(x: f32) -> f32 {
    let ax = x * 5.3;
    let b = x * 26.7 - 13.35;
    b - ((x + x - 1.0) * ax - (ax - 2.65))
}

fn bass_pro_geq_db(x: f32) -> f32 {
    let ax = x * 19.2;
    let c = x * x * 38.4 - ax;
    (x + x - 1.0) * c - (c - (ax - 9.6)) + (x * 4.8 - 2.4)
}

fn stepped(x: f32, k: f32, n: i32) -> f32 {
    let v = x.clamp(0.0, 1.0) * k - n as f32;
    let v = if v < 0.0 { v.round() } else { v };
    (v as i32).clamp(-n, n) as f32
}

fn log_ratio(c: f64) -> f32 {
    let c = c.clamp(-0.9998, 0.9998);
    (2.0 * ((1.0 + c) / (1.0 - c)).ln()) as f32
}

fn feedback_knee(r: f32) -> f32 {
    3.601_805_4 / r + 0.840_284_1 - 1.440_552_4 / (r.sqrt() * r) + 0.05
}

fn flex_ratio(c: f32) -> f32 {
    let f = if c == 0.0 {
        0.5
    } else if c < 0.001 {
        0.001 * 0.002
    } else if c > 0.999 {
        (4.0 - 1.998) * 0.999 - 1.0
    } else if c <= 0.5 {
        2.0 * c * c
    } else {
        (4.0 - 2.0 * c) * c - 1.0
    };
    (1.0 / f - 1.0).powi(2)
}

fn exp_less_two(k: f32, c: f32, x: f32) -> f32 {
    (x.clamp(0.0, 1.0) * k + c).exp() - 2.0
}

fn object(lo: f64, hi: f64, log: bool, x: f32) -> f32 {
    let x = f64::from(x);
    if log {
        10f64.powf(lo.log10() + (hi.log10() - lo.log10()) * x) as f32
    } else {
        (lo + (hi - lo) * x) as f32
    }
}

fn legacy_cutoff_hz(x: f32) -> f32 {
    let z = 6.15_f64 * f64::from(x.clamp(0.0, 1.0));
    let mut sum = 0.0_f64;
    let mut term = 1.0_f64;
    for k in 1..=8 {
        term *= z / f64::from(k);
        sum += term;
    }
    let v = (sum * 0.002_572_831_7).min(1.0) + 0.002;
    (44_011.976 * 0.495 * v) as f32
}

#[cfg(test)]
mod tests {
    use super::FormulaId;

    #[test]
    fn display_laws_round_and_clamp_as_the_reference_prints_them() {
        use FormulaId::{
            BassProGainDb, BassProMasterDb, BiteBits, PsycheDetuneCents, RotatorFast, RotatorMixDb,
        };
        // Below 0 the detune rounds half away from zero; above it truncates (0.505 → 1.005).
        assert_eq!(PsycheDetuneCents.eval(0.005), -49.0);
        assert_eq!(PsycheDetuneCents.eval(0.505), 1.0);
        assert_eq!(PsycheDetuneCents.eval(1.0), 50.0);
        assert_eq!(BassProGainDb.eval(0.0), f32::NEG_INFINITY);
        assert!(BassProGainDb.eval(1.0).abs() < 1e-3);
        assert!((BassProMasterDb.eval(1.0) - 17.0).abs() < 1e-3);
        assert_eq!(BiteBits.eval(0.065), 2.0);
        assert_eq!(BiteBits.eval(0.07), 3.0);
        assert_eq!(BiteBits.eval(1.0), 16.0);
        assert_eq!(RotatorMixDb.eval(0.0), f32::NEG_INFINITY);
        assert!((RotatorMixDb.eval(0.5) + 18.0).abs() < 1e-3);
        assert_eq!(RotatorFast.eval(0.5), 0.0);
        assert_eq!(RotatorFast.eval(0.505), 1.0);
    }

    #[test]
    fn the_flex_knob_is_linear_at_half_and_bows_either_side() {
        let shape = |c| FormulaId::FlexShape.eval(c);
        assert!(shape(0.5).abs() < 1e-6);
        assert!(shape(0.0).abs() < 1e-6, "zero reads as linear");
        assert!(shape(0.25) > 0.0);
        assert!(shape(0.75) < 0.0);
        // f(0.25) = 0.125 and f(0.75) = 0.875: ratios 49 and 1/49.
        assert!((shape(0.25) - 49f32.ln()).abs() < 1e-5, "{}", shape(0.25));
        assert!((shape(0.75) + 49f32.ln()).abs() < 1e-5, "{}", shape(0.75));
        // The end branches: ±2·ln(1/(2·10⁻⁶)) ≈ ±26.24 (f32 rounding of 1/f − 1 near 1 shifts
        // the upper end slightly).
        assert!((shape(0.0005) - 26.24).abs() < 0.01, "{}", shape(0.0005));
        assert!((shape(0.9995) + 26.24).abs() < 0.2, "{}", shape(0.9995));
    }

    #[test]
    fn the_attack_knob_is_odd_and_bends_hardest_at_its_ends() {
        let shape = |c| FormulaId::AttackShape.eval(c);
        assert!((shape(-0.4) + shape(0.4)).abs() < 1e-6);
        assert!(shape(1.0) < shape(0.5) && shape(0.5) < 0.0);
        // b = √(5·10⁵) / 2·10⁴ at 0.5 and 1 / 2·10⁴ at 1: ln(b / (1 + b)).
        assert!((shape(0.5) + 3.377_05).abs() < 1e-4, "{}", shape(0.5));
        assert!((shape(1.0) + 9.903_54).abs() < 1e-4, "{}", shape(1.0));
    }
}
