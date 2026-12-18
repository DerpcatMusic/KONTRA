//! Wave 2 Kontakt `SV_BP2` (`53`), `SV_BP4` (`56`), `SV_BP6` (`60`),
//! `BP2POLE` (`4`), and `BP4POLE` (`10`) band-pass gain oracle tests against
//! `docs/re/kontakt-bindings/filter-responses.tsv` (steps 15–28).
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

use std::f64::consts::TAU;

use kontra_effects::summed::{run, stages};
use kontra_engine::ir;
use kontra_format_kontakt::slot_types;

const SR: u32 = 48_000;

fn filter_from_slot_types(kind_id: i32, cutoff: f32, resonance: f32) -> ir::Filter {
    let all = slot_types();
    let st = all
        .iter()
        .find(|s| s.subtype && s.id == kind_id)
        .unwrap_or_else(|| panic!("missing filter subtype {kind_id} in slot_types()"));
    let mut kind = st.effect.as_ref().expect("filter slot effect").kind.clone();
    for (knob, field, law) in st.laws.iter() {
        let x = match knob {
            ir::SlotKnob::Cutoff => Some(cutoff),
            ir::SlotKnob::Resonance => Some(resonance),
            _ => None,
        };
        if let Some(val) = x
            && let Some(dst) = field.field_mut(&mut kind)
        {
            *dst = law.eval(val);
        }
    }
    match kind {
        ir::EffectKind::Filter(f) => f,
        other => panic!("expected Filter for subtype {kind_id}, got {other:?}"),
    }
}

fn measure_sine_gain_db(f: ir::Filter, hz: f64) -> f64 {
    let frames = 16_384usize;
    let start = 8_192usize;
    let amp = 0.1f32;
    let mut io: Vec<[f32; 2]> = (0..frames)
        .map(|i| {
            let s = amp * (TAU * hz * i as f64 / f64::from(SR)).sin() as f32;
            [s, s]
        })
        .collect();
    let mut st = stages(&[ir::EffectKind::Filter(f)], SR);
    run(&mut st, &mut io);

    let slice = &io[start..];
    let (mut re, mut im) = (0.0f64, 0.0f64);
    for (k, frame) in slice.iter().enumerate() {
        let idx = start + k;
        let ang = TAU * hz * idx as f64 / f64::from(SR);
        let x = f64::from(frame[0]);
        re += x * ang.cos();
        im -= x * ang.sin();
    }
    let out_amp = 2.0 * (re * re + im * im).sqrt() / slice.len() as f64;
    20.0 * (out_amp / f64::from(amp)).max(1e-12).log10()
}

/// Verifies `SV_BP2` (`53`) and `SV_BP4` (`56`) peak gain against Kontakt 8.13.1
/// `docs/re/kontakt-bindings/filter-responses.tsv` steps 15–20 and 22–27 within `< 0.15 dB`
/// (as well as `SV_BP6` `60` 0 dB center unity at `res = 0`).
#[test]
fn sv_bp2_and_sv_bp4_match_kontakt_oracle_within_0_15_db() {
    let oracle_rows: &[(u32, i32, f32, f32, f64)] = &[
        // SV_BP2 (53): steps 15..20
        (15, 53, 0.00, 0.0, -0.00),
        (16, 53, 0.25, 0.0, -0.00),
        (17, 53, 0.50, 0.0, -0.00),
        (18, 53, 0.75, 0.0, -0.00),
        (19, 53, 1.00, 0.0, -0.01),
        (20, 53, 0.50, 0.5, 15.48),
        // SV_BP4 (56): steps 22..27
        (22, 56, 0.00, 0.0, -0.00),
        (23, 56, 0.25, 0.0, -0.00),
        (24, 56, 0.50, 0.0, -0.00),
        (25, 56, 0.75, 0.0, -0.00),
        (26, 56, 1.00, 0.0, -0.01),
        (27, 56, 0.50, 0.5, 10.91),
    ];

    for &(step, kind, cutoff, res, want_db) in oracle_rows {
        let f = filter_from_slot_types(kind, cutoff, res);
        assert!(f.band_2v1, "step {step} kind {kind} must enable band_2v1");
        let probe_hz = f64::from(f.hz).clamp(10.0, 0.49 * f64::from(SR));
        let got_db = measure_sine_gain_db(f, probe_hz);
        let err = (got_db - want_db).abs();
        assert!(
            err < 0.15,
            "step {step} (kind={kind}, u={cutoff}, r={res}, hz={probe_hz:.2}): got {got_db:.3} dB vs oracle {want_db:.2} dB (err={err:.3} dB)"
        );
    }

    let sv_bp6 = filter_from_slot_types(60, 0.5, 0.0);
    assert!(sv_bp6.band_2v1);
    let bp6_db = measure_sine_gain_db(sv_bp6, f64::from(sv_bp6.hz));
    assert!(bp6_db.abs() < 0.15, "SV_BP6 @ res=0: {bp6_db:.3} dB");
}

/// Verifies Legacy `BP2POLE` (`4`) `gain == 1.45` and `BP4POLE` (`10`) `gain == 1.50`
/// without `band_2v1`, landing their Butterworth passband center gains within `< 0.10 dB`.
#[test]
fn legacy_bp2pole_and_bp4pole_apply_calibrated_tap_gains() {
    let bp2 = filter_from_slot_types(4, 0.5, 0.0);
    assert!(!bp2.band_2v1);
    assert!((bp2.gain - 1.45).abs() < 1e-5, "BP2POLE gain={}", bp2.gain);
    let bp2_db = measure_sine_gain_db(bp2, f64::from(bp2.hz));
    // 1.45 / sqrt(2) = +0.217 dB
    assert!(
        (bp2_db - 0.217).abs() < 0.10,
        "BP2POLE center={bp2_db:.3} dB"
    );

    let bp4 = filter_from_slot_types(10, 0.5, 0.0);
    assert!(!bp4.band_2v1);
    assert!((bp4.gain - 1.50).abs() < 1e-5, "BP4POLE gain={}", bp4.gain);
    let bp4_db = measure_sine_gain_db(bp4, f64::from(bp4.hz));
    // 1.50 / (2 * cos(pi/8)) = -1.811 dB
    assert!(
        (bp4_db - (-1.811)).abs() < 0.10,
        "BP4POLE center={bp4_db:.3} dB"
    );
}
