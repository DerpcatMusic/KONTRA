//! Legacy Reverb (0x15) measured impulse response verification: an impulse into
//! the left input across size, colour, damping, stereo narrowing, and predelay;
//! per case the frame of the first echo and the wet level of four windows, dB
//! re the impulse.
//!
//! Set `KONTRA_MEASURED_FIXTURES_DIR` to a directory containing
//! `legacy-reverb.tsv` to run against external measured fixtures.

use kontra_effects::processors::{Dsp, Responses, processor};
use kontra_ir as ir;

#[test]
fn the_legacy_reverb_matches_the_reference_render() {
    let path = std::env::var_os("KONTRA_MEASURED_FIXTURES_DIR")
        .map(std::path::PathBuf::from)
        .and_then(|dir| {
            let flat = dir.join("legacy-reverb.tsv");
            if flat.is_file() {
                Some(flat)
            } else {
                let nested = dir
                    .join("engine")
                    .join("fx-measured")
                    .join("legacy-reverb.tsv");
                nested.is_file().then_some(nested)
            }
        })
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .join("docs")
                .join("re")
                .join("engine")
                .join("fx-measured")
                .join("legacy-reverb.tsv")
        });
    // anti-slop:allow-silent-return optional local measured fixture table (absent in public mirror)
    let Ok(table) = std::fs::read_to_string(&path) else {
        return;
    };
    let windows = [(0.06, 0.1), (0.1, 0.2), (0.3, 0.4), (0.6, 0.8)];
    for line in table.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('\t').collect();
        let num = |i: usize| f[i].parse::<f32>().unwrap();
        let reverb =
            kontra_kontakt_effects::legacy_reverb::reverb(num(1), [num(2), num(3), num(4), num(5)]);
        let slot = ir::Effect {
            kind: ir::EffectKind::Reverb(reverb),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        let Dsp::Wet(mut unit, _) = processor(Some(&slot), 48_000, &Responses(&[], &[])) else {
            panic!("{}: no processor", f[0]);
        };
        let mut io = vec![[0.0f32; 2]; 48_000];
        io[0][0] = 1.0;
        for chunk in io.chunks_mut(256) {
            unit.process(chunk);
        }
        let left: Vec<f64> = io.iter().map(|s| f64::from(s[0])).collect();
        let first = left
            .iter()
            .skip(2)
            .position(|v| v.abs() > 1e-5)
            .map(|p| p + 2);
        assert_eq!(first, Some(f[6].parse().unwrap()), "{}: first echo", f[0]);
        for (k, (a, b)) in windows.iter().enumerate() {
            let w = &left[(a * 48_000.0) as usize..(b * 48_000.0) as usize];
            let db = 10.0 * (w.iter().map(|v| v * v).sum::<f64>() / w.len() as f64).log10();
            let want = f64::from(num(7 + k));
            assert!(
                (db - want).abs() < 0.3,
                "{} {a}-{b} s: {db:.2} dB, reference {want:.2}",
                f[0]
            );
        }
    }
}

#[test]
fn legacy_reverb_max_predelay_wraps_to_2914_while_lower_predelays_stay_exact() {
    let first_echo = |predelay_ms: f32| -> usize {
        // Test through the serialized BParFXReverb v0x50 import path.
        let public: Vec<u8> = [predelay_ms, 0.5_f32, 1.0, 0.5, 0.5]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        let kind = kontra_kontakt_effects::legacy_reverb::effect(0x50, &public)
            .expect("legacy reverb v0x50");
        let slot = ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        let Dsp::Wet(mut unit, _) = processor(Some(&slot), 48_000, &Responses(&[], &[])) else {
            panic!("legacy reverb processor");
        };
        let mut io = vec![[0.0f32; 2]; 16_384];
        io[0][0] = 1.0;
        for chunk in io.chunks_mut(256) {
            unit.process(chunk);
        }
        io.iter()
            .skip(2)
            .position(|f| f[0].abs() > 1e-5)
            .map(|p| p + 2)
            .expect("wet echo present")
    };

    // Knob 0.0 (0 ms) -> frame 2914.
    assert_eq!(first_echo(0.0), 2914);
    // Knob 0.5 (17.0625 ms = 819 frames) -> frame 3733 (unwrapped, exact).
    assert_eq!(first_echo(17.0625), 3733);
    // Knob 0.9 (~113.94 ms = 5469 frames <= 0x1fff) -> frame 8383 (unwrapped, exact).
    let ms_90 = 180.0 * ((4.511_f32 * 0.9).exp() - 1.0) / (4.511_f32.exp() - 1.0);
    let want_90 = 2914 + (ms_90 * 48.0) as usize;
    assert_eq!(first_echo(ms_90), want_90);
    // Knob 1.0 (180 ms = 8640 frames > 0x1fff) wraps to 0 predelay -> frame 2914 (not 11554).
    assert_eq!(first_echo(180.0), 2914);
}
