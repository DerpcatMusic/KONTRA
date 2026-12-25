//! The laws between an engine parameter's 0..=1 setting and what it means:
//! envelope stage times, the attack curve, levels, and the text a knob shows.
//! Each is a named [`Law`]; the law evaluator does the maths.

use kontra_ir::{self as ir, Law};
use kontra_script_ui::readout::{Readout, write};
use kontra_vm::Text;

use crate::{EnginePar, EnginePars, Group};

pub use kontra_ir::common::{
    ATTACK_CURVE, BIPOLAR, CUBE, LFO_FADE_IN, SIGNED_CUBE, SQUARE, STAGE_10S, STAGE_15S, STAGE_25S,
};

/// The setting at which `law` reaches `y`.
pub fn setting(law: &Law, y: f64) -> f64 {
    law.inverse_f64(y).unwrap_or(0.0)
}

/// The cubic setting (over its unity point) of a level; negative reads as 0.
pub fn cube_root(level: f32) -> f64 {
    setting(&CUBE, f64::from(level.max(0.0)))
}

/// The 0..=1 setting of a stage `ms` long on a stage law.
pub fn stage_setting(law: &Law, ms: f64) -> f64 {
    setting(law, ms).clamp(0.0, 1.0)
}

/// The attack curve knob (raw / 500000 − 1) as a segment shape.
pub fn attack_shape(x: f64) -> f32 {
    ATTACK_CURVE.eval_unclamped_f64(BIPOLAR.eval_f64(x)) as f32
}

/// Inverse of [`attack_shape`], as a 0..=1 knob.
pub fn attack_x(shape: f32) -> f64 {
    setting(
        &BIPOLAR,
        ATTACK_CURVE.inverse_f64(f64::from(shape)).unwrap_or(0.0),
    )
}

/// Writes the text of parameter id `id` at `raw` (0..=1000000): its
/// translator readout, else the engine's own law; false when unknown.
pub fn text(pars: &EnginePars, id: i32, raw: i32, out: &mut Text) -> bool {
    text_for(pars, id, raw, None, out)
}

/// Writes the text of parameter id `id` at `raw` (0..=1000000), dispatching
/// subtype-specific readout laws when `subtype` is known.
pub fn text_for(
    pars: &EnginePars,
    id: i32,
    raw: i32,
    subtype: Option<i32>,
    out: &mut Text,
) -> bool {
    let Some(r) = pars.readout(id) else {
        return pars.get(id).is_some_and(|par| display(par, raw, out));
    };
    format_readout(r.for_subtype(subtype), raw, out)
}

/// Writes `raw` (0..=1000000) through readout `r`.
pub fn format_readout(r: &ir::Readout, raw: i32, out: &mut Text) -> bool {
    let x = raw.clamp(0, 1_000_000);
    if let Some(end) = [0, 1_000_000]
        .iter()
        .zip(r.ends)
        .find_map(|(&at, e)| e.filter(|_| x == at))
    {
        out.push(end);
        return true;
    }
    let x = x as f32 / 1e6;
    // A readout's line is shown as `lo + (hi − lo)·x` and its curve as
    // `e^(ln lo + x·(ln hi − ln lo))`, the line in f32 and the curve in f64 on
    // f32 logs, which round apart from the laws' own forms at ties (measured:
    // 1..100 at 0.05 reads 6.0, 1..10 reads 1.5, 31.25..4000 Hz at 0 reads
    // " 31.3", 1/32..32 Hz at 0.2 reads 0.13).
    let v = match r.law {
        ir::Law::Linear { lo, hi } => f64::from(lo + (hi - lo) * x),
        ir::Law::Exp { lo, hi } => {
            let (lo, hi) = (f64::from(lo.ln()), f64::from(hi.ln()));
            (lo + f64::from(x) * (hi - lo)).exp()
        }
        ref law => f64::from(law.eval(x)),
    };
    // A menu picks entry `floor(n·v)` of the law's value (the reference 8.13's Replika
    // quality on a line, Rotator's speed on its `x > 0.5` test).
    if let ir::Form::Menu(items) = r.form {
        let i = (v as f32 * items.len() as f32) as usize;
        out.push(
            items
                .get(i.min(items.len().saturating_sub(1)))
                .unwrap_or(&""),
        );
        return true;
    }
    // A level below the floor prints the bare text (the reference 8.13's Bass Pro gain).
    if v == f64::NEG_INFINITY {
        out.push("-inf");
        return true;
    }
    let readout = match r.form {
        ir::Form::Padded => Readout::Padded(v),
        ir::Form::Decimal => Readout::Signed(v),
        ir::Form::Wide => Readout::Wide(v),
        ir::Form::Whole => Readout::Whole(v),
        ir::Form::Ratio => Readout::Ratio(v),
        ir::Form::Pan => Readout::Pan,
        ir::Form::Hundredths => Readout::Hundredths(v),
        ir::Form::WideWhole => Readout::WideWhole(v),
        ir::Form::Blank | ir::Form::Menu(_) => return true,
        ir::Form::Times => return out.push_fmt(format_args!("x {v:.1}")),
        ir::Form::Bpm => return out.push_fmt(format_args!("{v:3.0} BPM")),
        ir::Form::NarrowWhole => return out.push_fmt(format_args!("{v:3.0}")),
        ir::Form::Note => {
            let n = v as i32;
            let name = moose_dsp::note::NAMES
                .get(n.rem_euclid(12) as usize)
                .unwrap_or(&"");
            return out.push_fmt(format_args!("{name}{}", n.div_euclid(12) - 2));
        }
        ir::Form::Rate if v.abs() < 1.0 => return out.push_fmt(format_args!("{v:.2}")),
        ir::Form::Rate => return out.push_fmt(format_args!("{v:.1}")),
    };
    write(readout, v, out)
}

/// Raw `0..=1_000_000` threshold below which cubic level dB readouts collapse
/// to `"-inf"`. Matches Kontakt's `cubic_db` floor (`x³ < 1e-9`, i.e.
/// `raw < 1_000` / `< -180 dB` below full scale) while keeping every measured
/// Kontakt 8.13.1 probe point (`raw >= 1_000`) exact.
const DB_FLOOR_RAW: i32 = 1_000;

/// Writes the display of `par` at `raw` (0..=1000000); false when unknown.
pub fn display(par: EnginePar, raw: i32, out: &mut Text) -> bool {
    let clamped = raw.clamp(0, 1_000_000);
    let x = f64::from(clamped) / 1e6;
    let readout = match par {
        // A Send Levels knob sets its level by the volume law
        // (`EffectPar::Send`), so it reads as a volume does.
        EnginePar::Volume | EnginePar::SendLevel(_) => Readout::Db(12.0),
        // The Gainer's gain and send dry level read as an output level (16·x³; oracle 2026-10-29, KE154).
        EnginePar::EffectOutput | EnginePar::EffectDry | EnginePar::GainerGain => Readout::Db(24.0),
        EnginePar::Sustain => Readout::Db(0.0),
        EnginePar::Tune => Readout::Tune,
        EnginePar::Attack | EnginePar::Hold => Readout::Padded(STAGE_15S.eval_f64(x)),
        EnginePar::Decay | EnginePar::Release => Readout::Padded(STAGE_25S.eval_f64(x)),
        EnginePar::Pan => Readout::Pan,
        EnginePar::RouteIntensity => Readout::Padded(100.0 * SQUARE.eval_f64(x)),
        EnginePar::RouteDepth => Readout::Signed(100.0 * SIGNED_CUBE.eval_f64(x)),
        _ => return false,
    };
    let effective_x = if matches!(readout, Readout::Db(_)) && clamped < DB_FLOOR_RAW {
        0.0
    } else {
        x
    };
    write(readout, effective_x, out)
}

/// The point of an AHDSR's breakpoints a stage parameter sets, and its
/// time law.
#[must_use]
pub fn stage_point(par: EnginePar) -> Option<(usize, ir::Law)> {
    Some(match par {
        EnginePar::Attack | EnginePar::AttackCurve => (0, STAGE_15S),
        EnginePar::Hold => (1, STAGE_15S),
        EnginePar::Decay | EnginePar::Sustain => (2, STAGE_25S),
        EnginePar::Release => (3, STAGE_25S),
        _ => return None,
    })
}

/// The index of the breakpoints modulator `slot` of `g` routes from, also
/// through the transfer table a shaped (curved) envelope reads.
#[must_use]
pub fn routed_index(g: &Group, slot: i32) -> Option<usize> {
    g.mods
        .iter()
        .filter(|m| i32::from(m.slot) == slot)
        .find_map(|m| match m.route.driver()? {
            ir::Source::Shaped(n) => match g.shapers.get(usize::from(n))?.source {
                ir::Source::Envelope(n) => Some(usize::from(n)),
                _ => None,
            },
            ir::Source::Envelope(n) => Some(usize::from(n)),
            _ => None,
        })
}

/// The breakpoints modulator `slot` of `g` routes from.
#[must_use]
pub fn routed_envelope(g: &Group, slot: i32) -> Option<&ir::Breakpoints> {
    g.envelopes.get(routed_index(g, slot)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dolce's EQ AHDSRs (110 instruments) curve their envelope through a
    /// transfer table; `set_engine_par($ENGINE_PAR_ATTACK, .., slot)` still
    /// names the breakpoints behind it.
    #[test]
    fn a_shaped_envelope_slot_names_its_breakpoints() {
        let mut g = Group::standard();
        g.shapers.push(ir::Transfer {
            source: ir::Source::Envelope(2),
            ..ir::Transfer::default()
        });
        g.mods.push(ir::Mod {
            name: String::new(),
            slot: 1,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Volume, 1.0),
        });
        assert_eq!(routed_index(&g, 1), Some(2));
        assert_eq!(routed_index(&g, 0), None);
    }

    /// A Send Levels knob reads in dB as a volume does, the law it sets by:
    /// Una Corda's saved 0.0625 labels its Space knob.
    #[test]
    fn a_send_level_reads_in_db() {
        let raw = (crate::par_values::UNITY_VOLUME * 0.0625f64.cbrt()).round() as i32;
        let (mut send, mut volume) = (Text::EMPTY, Text::EMPTY);
        assert!(display(EnginePar::SendLevel(0), raw, &mut send));
        assert!(display(EnginePar::Volume, raw, &mut volume));
        assert_eq!(send.as_str(), volume.as_str());
        assert_eq!(send.as_str(), "-24.0");
        let mut out = Text::EMPTY;
        assert!(display(EnginePar::SendLevel(3), 0, &mut out));
        assert_eq!(out.as_str(), "-inf");
    }

    const RAWS: std::ops::RangeInclusive<i32> = 0..=1_000_000;

    fn old_stage_ms(top_ms: f64, x: f64) -> f64 {
        let (low, high) = (2f64.ln(), (top_ms + 2.0).ln());
        ((low + (high - low) * x).exp() - 2.0).max(0.0)
    }

    fn old_stage_x(top_ms: f64, ms: f64) -> f64 {
        let (low, high) = (2f64.ln(), (top_ms + 2.0).ln());
        (((ms + 2.0).ln() - low) / (high - low)).clamp(0.0, 1.0)
    }

    /// Every setting keeps the frames, saved ms and read-back setting the
    /// hand-written law gave it.
    #[test]
    fn stage_laws_keep_every_settings_frames_and_read_back() {
        let frames = |ms: f64, rate: f64| (ms * rate / 1000.0).round() as u32;
        for (law, top) in [
            (STAGE_15S, 15_000.0),
            (STAGE_25S, 25_000.0),
            (STAGE_10S, 10_002.0),
        ] {
            for raw in RAWS {
                let x = f64::from(raw) / 1e6;
                let (old, new) = (old_stage_ms(top, x), law.eval_f64(x));
                assert_eq!(old as f32, new as f32, "{top} ms at {raw}");
                for rate in [44_100.0, 48_000.0, 96_000.0] {
                    assert_eq!(frames(old, rate), frames(new, rate), "{top} ms at {raw}");
                }
                let back = |x: f64| (x * 1e6).round() as i32;
                assert_eq!(
                    back(old_stage_x(top, old)),
                    back(stage_setting(&law, new)),
                    "{top} ms at {raw}"
                );
            }
        }
    }

    fn old_attack_shape(x: f64) -> f32 {
        let c = (x * 2.0 - 1.0).clamp(-1.0, 1.0);
        let b = f64::from(((1.0 - c.abs()) * 500_000f64.ln() - 20_000f64.ln()).exp() as f32);
        let k = if c > 0.0 {
            (b / (1.0 + b)).ln()
        } else {
            ((1.0 + b) / b).ln()
        };
        k as f32
    }

    fn old_attack_x(shape: f32) -> f64 {
        let k = f64::from(shape);
        if k == 0.0 {
            return 0.5;
        }
        let b = 1.0 / k.abs().exp_m1();
        let c = (1.0 - (b.ln() + 20_000f64.ln()) / 500_000f64.ln()).clamp(0.0, 1.0);
        0.5 * (1.0 - k.signum() * c)
    }

    #[test]
    fn attack_curve_keeps_every_settings_shape_and_read_back() {
        for raw in RAWS {
            let x = f64::from(raw) / 1e6;
            let shape = attack_shape(x);
            assert_eq!(shape.to_bits(), old_attack_shape(x).to_bits(), "{raw}");
            assert_eq!(
                (attack_x(shape) * 1e6).round(),
                (old_attack_x(shape) * 1e6).round(),
                "{raw}"
            );
        }
    }

    #[test]
    fn route_displays_keep_every_settings_text() {
        let text = |r: Readout, x: f64| {
            let mut t = Text::EMPTY;
            assert!(write(r, x, &mut t));
            t.as_str().to_owned()
        };
        for raw in RAWS.step_by(7) {
            let x = f64::from(raw) / 1e6;
            assert_eq!(
                show(EnginePar::RouteIntensity, raw),
                text(Readout::Padded(100.0 * x * x), x)
            );
            assert_eq!(
                show(EnginePar::RouteDepth, raw),
                text(Readout::Signed(100.0 * (2.0 * x - 1.0).powi(3)), x)
            );
        }
    }

    fn show(par: EnginePar, raw: i32) -> String {
        let mut t = Text::EMPTY;
        assert!(display(par, raw, &mut t));
        t.as_str().to_owned()
    }

    /// Kontakt 8.13.1's answers (probe in the module docs).
    #[test]
    fn displays_match_kontakt() {
        use EnginePar as P;
        let cases: &[(P, &[(i32, &str)])] = &[
            (
                P::Volume,
                &[
                    (0, "-inf"),
                    (1000, "-167.4"),
                    (100_000, "-47.8"),
                    (400_000, "-11.8"),
                    (500_000, "-6.0"),
                    (600_000, "-1.3"),
                    (630_859, "0.0"),
                    (700_000, "2.7"),
                    (900_000, "9.3"),
                    (1_000_000, "12.0"),
                ],
            ),
            (
                P::EffectOutput,
                &[
                    (0, "-inf"),
                    (1000, "-155.4"),
                    (100_000, "-35.8"),
                    (250_000, "-12.0"),
                    (500_000, "6.0"),
                    (750_000, "16.5"),
                    (1_000_000, "24.0"),
                ],
            ),
            (
                P::RouteIntensity,
                &[
                    (0, " 0.00"),
                    (250_000, "  6.2"),
                    (500_000, " 25.0"),
                    (750_000, " 56.2"),
                    (1_000_000, "100.0"),
                ],
            ),
            (
                P::RouteDepth,
                &[
                    (0, "-100.0"),
                    (100_000, "-51.2"),
                    (400_000, "-0.8"),
                    (500_000, "0.0"),
                    (750_000, "12.5"),
                ],
            ),
            (
                P::GainerGain,
                &[
                    (0, "-inf"),
                    (300_000, "-7.3"),
                    (400_000, "0.2"),
                    (900_000, "21.3"),
                ],
            ),
            (
                P::Sustain,
                &[
                    (0, "-inf"),
                    (1000, "-179.4"),
                    (100_000, "-59.8"),
                    (250_000, "-36.0"),
                    (500_000, "-18.0"),
                    (750_000, "-7.5"),
                    (1_000_000, "0.0"),
                ],
            ),
            (
                P::Tune,
                &[
                    (0, "-36.00"),
                    (250_000, "-18.00"),
                    (500_000, "0.00"),
                    (504_000, "0.29"),
                    (1_000_000, "36.00"),
                ],
            ),
            (
                P::Attack,
                &[
                    (0, " 0.00"),
                    (1000, " 0.02"),
                    (100_000, "  2.9"),
                    (250_000, " 16.6"),
                    (500_000, "171.2"),
                    (750_000, "  1.6k"),
                    (1_000_000, " 15.0k"),
                ],
            ),
            (
                P::Release,
                &[
                    (0, " 0.00"),
                    (1000, " 0.02"),
                    (100_000, "  3.1"),
                    (250_000, " 19.1"),
                    (500_000, "221.6"),
                    (750_000, "  2.4k"),
                    (1_000_000, " 25.0k"),
                ],
            ),
            (
                P::Pan,
                &[
                    (0, "100 L"),
                    (1000, "100 L"),
                    (250_000, "50 L"),
                    (495_000, "1 L"),
                    (497_500, "Center"),
                    (500_000, "Center"),
                    (502_600, "Center"),
                    (505_000, "1 R"),
                    (507_500, "1 R"),
                    (750_000, "50 R"),
                    (1_000_000, "100 R"),
                ],
            ),
        ];
        for (par, values) in cases {
            for &(raw, want) in *values {
                assert_eq!(show(*par, raw), want, "{par:?} {raw}");
            }
        }
    }

    /// Near-zero cubic gain settings (`raw < 1_000`, `x³ < 1e-9`) must format as
    /// `"-inf"` instead of absurd sub-floor readouts like `"-346.8"`, while
    /// preserving every Kontakt 8.13.1 measured point at `raw >= 1_000`.
    #[test]
    fn sub_floor_db_readouts_format_as_neg_inf() {
        use EnginePar as P;
        for par in [
            P::Volume,
            P::SendLevel(0),
            P::EffectOutput,
            P::EffectDry,
            P::GainerGain,
            P::Sustain,
        ] {
            for raw in [-10, 0, 1, 2, 10, 100, 999] {
                assert_eq!(show(par, raw), "-inf", "{par:?} at raw={raw}");
            }
        }
        assert_eq!(show(P::Volume, 1_000), "-167.4");
        assert_eq!(show(P::EffectOutput, 1_000), "-155.4");
        assert_eq!(show(P::Sustain, 1_000), "-179.4");
    }
}
