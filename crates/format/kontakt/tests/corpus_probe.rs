//! Integration parity tests for Wave 2 FX modules, held/opaque engine pars,
//! and optional real-corpus checks (`/data/main/Libraries/Kontakt`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[test]
fn opaque_engine_pars_reduced_to_three_ir_pending_controls() {
    let opaque: BTreeSet<&'static str> = kontra_format_kontakt::engine_pars()
        .into_iter()
        .filter(|p| {
            matches!(
                p.drives,
                kontra_ir::Drives::Engine(kontra_ir::EnginePar::Opaque(_))
            )
        })
        .map(|p| p.name)
        .collect();
    let expected: BTreeSet<&'static str> =
        ["$ENGINE_PAR_ENVF_ADAPTION", "$ENGINE_PAR_TRANSIENT_SIZE"]
            .into_iter()
            .collect();
    assert_eq!(opaque, expected, "unexpected opaque pars: {opaque:?}");
}

#[test]
fn seven_new_fx_and_all_new_script_pars_are_registered() {
    let pars = kontra_format_kontakt::engine_pars();
    let names: BTreeSet<&'static str> = pars.iter().map(|p| p.name).collect();
    for required in [
        "$ENGINE_PAR_SF100_NORMAL_GAIN",
        "$ENGINE_PAR_SF100_OD_GAIN",
        "$ENGINE_PAR_CS_DISTORTION",
        "$ENGINE_PAR_EPP_DRIVE",
        "$ENGINE_PAR_FUZZ_AMOUNT",
        "$ENGINE_PAR_BIGFUZZ_SUSTAIN",
        "$ENGINE_PAR_REVERBDELIGHT_VOLUME",
        "$ENGINE_PAR_SP_DIVERGENCE",
        "$ENGINE_PAR_SEQ_HP",
        "$ENGINE_PAR_SEQ_HP_FREQ",
        "$ENGINE_PAR_SEQ_LP",
        "$ENGINE_PAR_SEQ_LP_FREQ",
        "$ENGINE_PAR_COMP_TYPE",
        "$ENGINE_PAR_COMP_LINK",
        "$ENGINE_PAR_DISTORTION_TYPE",
        "$ENGINE_PAR_TR_SMOOTH",
        "$ENGINE_PAR_FLAIR_RATE_UNIT",
        "$ENGINE_PAR_DS_MONO",
        "$ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE",
        "$ENGINE_PAR_LP_CUTOFF",
        "$ENGINE_PAR_HP_CUTOFF",
        "$ENGINE_PAR_FILTER_LADDER_HQ",
        "$ENGINE_PAR_S1200_FILTER_MODE",
    ] {
        assert!(names.contains(required), "missing engine par {required}");
    }
}

fn collect_files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            collect_files(&p, ext, out);
        } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            out.push(p);
        }
    }
}

#[test]
#[ignore = "reads /data/main/Libraries/Kontakt"]
fn corpus_vista_and_multis_load_with_new_wave2_fidelity() {
    let root = Path::new("/data/main/Libraries/Kontakt");
    if !root.exists() {
        return;
    }
    let mut vista_nkis = Vec::new();
    collect_files(
        &root.join("Performance Samples Vista"),
        "nki",
        &mut vista_nkis,
    );
    for p in &vista_nkis {
        let Ok(inst) = kontra_format_kontakt::load(p) else {
            continue;
        };
        let auto_vol: Vec<_> = inst
            .diagnostics
            .iter()
            .filter(|d| d.feature == "MIDI automation of volume")
            .collect();
        assert!(
            auto_vol.is_empty(),
            "Vista {} still had MIDI automation of volume: {auto_vol:?}",
            p.display()
        );
    }

    let mut nkms = Vec::new();
    collect_files(root, "nkm", &mut nkms);
    let mut checked = 0usize;
    let mut with_outputs = 0usize;
    let mut with_session = 0usize;
    for p in nkms.iter().take(15) {
        if let Ok(m) = kontra_format_kontakt::multi_load(p, None, &[]) {
            checked += 1;
            if !m.outputs.is_empty() {
                with_outputs += 1;
            }
            if m.session_state.is_some() {
                with_session += 1;
            }
        }
    }
    assert!(checked > 0, "expected multis in corpus");
    assert!(
        with_outputs > 0,
        "expected .nkm output strips ({checked} checked, {with_session} session)"
    );
}
