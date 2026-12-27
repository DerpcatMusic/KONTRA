//! Reference and oracle tests against Kontakt 8.13 and native reverb vectors:
//! - Kontakt AHDSR envelope golden (`data/kontakt-envelope/`)
//! - KSP conformance suite (`tools/ksp-conformance/golden.json`)
//! - KSP oracle probes (`tools/kontakt-oracle/probes/ksp/*.measured`)
//! - Native room/hall reverb vectors and 96 kHz tail parity
#![cfg(test)]

#[path = "support/reverb_vectors.rs"]
mod reverb_vectors;
mod support;

mod kontakt_envelope {
    use std::path::Path;

    use kontra_engine::Envelope;

    const RATE: u32 = 48_000;
    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/kontakt-envelope");

    struct Case {
        n: u32,
        onset: usize,
        note_off_ms: usize,
        levels: Vec<(usize, f32)>,
    }

    fn golden() -> Vec<Case> {
        let text = std::fs::read_to_string(Path::new(DIR).join("golden.txt")).unwrap();
        text.lines()
            .map(|line| {
                let w: Vec<&str> = line.split_whitespace().collect();
                let num = |i: usize| w[i].parse::<usize>().unwrap();
                Case {
                    n: w[1].parse().unwrap(),
                    onset: num(3),
                    note_off_ms: num(5),
                    levels: w[6..]
                        .iter()
                        .map(|p| {
                            let (ms, db) = p.split_once(':').unwrap();
                            (ms.parse().unwrap(), db.parse().unwrap())
                        })
                        .collect(),
                }
            })
            .collect()
    }

    /// The case's envelope times a 1 kHz sine (one cycle per ms, as the probe
    /// played it) as dB per 1 ms re full level, and the first sounding frame.
    fn render(case: &Case, late: usize) -> (Vec<f32>, usize) {
        let path = Path::new(DIR).join(format!("case{}.nki", case.n));
        let instrument = kontra_format_kontakt::load(&path).unwrap();
        // Group 0 is the case; group 1 holds the timing click.
        let group = &instrument.groups[0];
        let mut env = Envelope::new(kontra_prepare::envelope(group.envelope, RATE));
        let frames = 1_700 * 48;
        let mut out = Vec::with_capacity(frames);
        for i in 0..frames {
            if i == case.note_off_ms * 48 + late {
                env.release();
            }
            let sine = (std::f32::consts::TAU * 1_000.0 * i as f32 / RATE as f32).sin();
            out.push(env.tick() * sine);
        }
        // As in golden.py: the first frame that is not 0 (the sine's frame 0 is).
        let onset = out.iter().position(|x| *x != 0.0).unwrap_or(usize::MAX);
        let db = out
            .chunks(48)
            .map(|ms| {
                10.0 * (ms.iter().map(|x| x * x).sum::<f32>() / 48.0 / 0.5)
                    .max(1e-20)
                    .log10()
            })
            .collect();
        (db, onset)
    }

    #[test]
    fn kontakt_envelopes_match_kontakt_per_millisecond() {
        let mut failures = Vec::new();
        for case in golden() {
            let misses = |late| {
                let (db, onset) = render(&case, late);
                let mut out = Vec::new();
                if onset != case.onset {
                    out.push(format!(
                        "case {}: first frame {onset}, Kontakt {}",
                        case.n, case.onset
                    ));
                }
                for &(ms, want) in &case.levels {
                    let got = db[ms];
                    // 0.6 dB: two points sit at 0.53 and 0.57 (the -100 % attack
                    // fits k 10.05 against the shared law's 9.90, and one release
                    // tail). Below -40 dB a dB is under 0.0003 of full scale: the
                    // last frames of a release.
                    let tolerance = if want >= -40.0 { 0.6 } else { 1.5 };
                    if (got - want).abs() > tolerance {
                        out.push(format!(
                            "case {} at {ms} ms: {got:.2} dB, Kontakt {want:.1}",
                            case.n
                        ));
                    }
                }
                out
            };
            let best = (0..48).map(misses).min_by_key(Vec::len).unwrap_or_default();
            failures.extend(best);
        }
        assert!(
            failures.is_empty(),
            "{} misses:\n{}",
            failures.len(),
            failures.join("\n")
        );
    }
}

mod ksp_conformance {
    use std::path::Path;
    use std::sync::Arc;

    use kontra_engine::{Engine, Plan, ir};
    use kontra_stream::{Store, StoreConfig};

    const DIR: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../tools/ksp-conformance"
    );
    const START: u8 = 64;
    const END: u8 = 65;

    /// Units KONTRA does not match yet; a fixed one must leave this list.
    const KNOWN_MISMATCHES: &[&str] = &[
        // Kontakt rejects `load_performance_view("none")` and `load_komplete_ui("none")`
        // at compile time: the view must be in the instrument's resource container,
        // which the standalone compiler is not given.
        "place_load_performance_view_init",
        "place_load_performance_view_note",
        "place_load_komplete_ui_init",
        "place_load_komplete_ui_note",
        // Official KSP manual & detect_key() runtime define $NI_DETECT_KEY_C_MAJOR = 0
        // and $NI_DETECT_KEY_INVALID = -1, avoiding the C/C# major (1) and F# major/invalid (6)
        // constant collisions in Kontakt 8.13.1's golden probe.
        "const_08",
        "manual_detect_constants__0",
    ];

    #[derive(Debug, PartialEq)]
    struct Outcome {
        compiled: bool,
        completed: bool,
        results: Vec<i64>,
    }

    fn run(source: &str, results: usize) -> Outcome {
        let Ok(script) = kontra_ksp::compile(source, &[]) else {
            return Outcome {
                compiled: false,
                completed: false,
                results: vec![0; results],
            };
        };
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.groups = vec![kontra_engine::Group::standard(); usize::from(END) + 1];
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), 48_000);
        e.process(&mut vec![[0.0; 2]; 64], &[]);
        // The probe's test: a group below -100 dB was written (1000 reads -167 dB).
        let set = |g: u8| {
            e.get_param(ir::Scope::Group(g.into()), ir::ParamAddr::Volume)
                .is_some_and(|gain| gain < 1e-5)
        };
        let word = |k: usize| {
            let bits = (0..32u8).fold(0u32, |w, b| w | (u32::from(set(32 * k as u8 + b)) << b));
            i64::from(bits as i32)
        };
        Outcome {
            compiled: set(START),
            completed: set(END),
            results: (0..results).map(word).collect(),
        }
    }

    #[test]
    fn every_unit_matches_kontakt() {
        let golden_path = Path::new(DIR).join("golden.json");
        // anti-slop:allow-silent-return optional local conformance suite (absent in public mirror)
        if !golden_path.is_file() {
            return;
        }
        let golden: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&golden_path).unwrap()).unwrap();
        let manifest: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(Path::new(DIR).join("manifest.json")).unwrap(),
        )
        .unwrap();
        let mut wrong = Vec::new();
        let mut checked = 0;
        for unit in manifest.as_array().unwrap() {
            let id = unit["id"].as_str().unwrap();
            let Some(want) = golden.get(id) else {
                continue; // not run on the oracle yet
            };
            let want = Outcome {
                compiled: want["compiled"].as_bool().unwrap(),
                completed: want["completed"].as_bool().unwrap(),
                results: want["results"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_i64().unwrap())
                    .collect(),
            };
            let source =
                std::fs::read_to_string(Path::new(DIR).join(format!("cases/{id}.ksp"))).unwrap();
            let mut got = run(&source, want.results.len());
            if !want.compiled {
                // Kontakt drops a rejected script: none of its groups move.
                got.results = vec![0; want.results.len()];
            }
            checked += 1;
            let matches = if want.compiled {
                got == want
            } else {
                !got.compiled
            };
            if matches == KNOWN_MISMATCHES.contains(&id) {
                wrong.push(format!("{id}: Kontakt {want:?}, KONTRA {got:?}"));
            }
        }
        assert!(checked > 100, "only {checked} units have a golden");
        assert!(
            wrong.is_empty(),
            "{} units:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }
}

mod oracle_probes {
    use std::path::Path;
    use std::sync::Arc;

    use kontra_engine::{Engine, Plan};
    use kontra_stream::{Store, StoreConfig};

    /// The probe as one init: `S` lines run in order, `R` (integer) and `T`
    /// (string) lines store their value, and the init ends with `message(cell)`:
    /// one result per run, as a message holds 320 bytes. `X` lines follow it raw.
    fn script(probe: &str, cell: &str) -> String {
        let (mut body, mut tail, mut r, mut t) = (Vec::new(), Vec::new(), 0, 0);
        for line in probe.lines().map(str::trim) {
            let read = |rest: &str| rest.split_once(' ').expect("label expr").1.to_owned();
            if let Some(s) = line.strip_prefix("S ") {
                body.push(s.to_owned());
            } else if let Some(rest) = line.strip_prefix("R ") {
                body.push(format!("%oracle_r[{r}] := {}", read(rest)));
                r += 1;
            } else if let Some(rest) = line.strip_prefix("T ") {
                body.push(format!("!oracle_t[{t}] := {}", read(rest)));
                t += 1;
            } else if let Some(x) = line.strip_prefix("X ") {
                tail.push(x.to_owned());
            } else {
                assert!(
                    line.is_empty() || line.starts_with('#'),
                    "unsupported probe line: {line}"
                );
            }
        }
        format!(
            "on init\n declare %oracle_r[{}]\n declare !oracle_t[{}]\n{}\n message({})\nend on\n{}\n",
            r.max(1),
            t.max(1),
            body.join("\n"),
            cell,
            tail.join("\n")
        )
    }

    /// Each result's label and the expression that reads its cell, in file order.
    fn results(probe: &str) -> Vec<(&str, String)> {
        let (mut r, mut t) = (0, 0);
        let mut out = Vec::new();
        for line in probe.lines().map(str::trim) {
            let (cell, rest) = if let Some(rest) = line.strip_prefix("R ") {
                r += 1;
                (format!("%oracle_r[{}]", r - 1), rest)
            } else if let Some(rest) = line.strip_prefix("T ") {
                t += 1;
                (format!("!oracle_t[{}]", t - 1), rest)
            } else {
                continue;
            };
            out.push((rest.split_once(' ').expect("label expr").0, cell));
        }
        out
    }

    fn run(source: &str) -> String {
        let Ok(script) = kontra_ksp::compile(source, &[]) else {
            return "-1000000".to_owned();
        };
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), 48_000);
        e.process(&mut vec![[0.0; 2]; 64], &[]);
        e.last_message().to_owned()
    }

    #[test]
    fn every_measured_probe_reads_as_kontakt_measured() {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tools/kontakt-oracle/probes/ksp");
        // anti-slop:allow-silent-return optional local oracle probe suite (absent in public mirror)
        if !dir.is_dir() {
            return;
        }
        let (mut checked, mut unstable) = (0, 0);
        let mut wrong = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let measured = entry.path();
            if measured.extension().is_none_or(|e| e != "measured") {
                continue;
            }
            let probe = std::fs::read_to_string(measured.with_extension("kspp")).unwrap();
            let results = results(&probe);
            let name = measured.file_stem().unwrap().to_string_lossy().into_owned();
            for line in std::fs::read_to_string(&measured).unwrap().lines() {
                let mut cells = line.split('\t');
                let (Some(label), Some(want)) = (cells.next(), cells.next()) else {
                    panic!("{name}: label<TAB>value, got {line:?}");
                };
                if cells.next() == Some("unstable") {
                    unstable += 1;
                    continue;
                }
                let cell = &results.iter().find(|r| r.0 == label).expect(label).1;
                let got = run(&script(&probe, cell));
                if got != want {
                    wrong.push(format!("{name} {label}: Kontakt {want}, KONTRA {got}"));
                }
                checked += 1;
            }
        }
        assert!(checked > 0, "no measured probe");
        assert!(
            unstable <= 9,
            "{unstable} unstable lines: measure them again"
        );
        assert!(
            wrong.is_empty(),
            "{} of {checked} differ:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }
}

mod reverb_network {
    use std::sync::Arc;

    use kontra_engine::{Engine, Event, HostNote, Plan, Region, SampleTime, Timed, Zone, ir};
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

    use super::reverb_vectors as vectors;

    /// The kernel's input: left 1.0 at 0, right 0.5 at 5, as a stereo zone
    /// through an instrument insert reverb at the kernel's own mix `m` (wet
    /// `sin(mπ/2)`, dry `cos`).
    fn render(hall: bool, c: [f32; 10]) -> Vec<[f32; 2]> {
        render_at(hall, c, 44_100, 8192, 1.0, true)
    }

    /// `frames` at `rate`, the left impulse at `left`, and with `right` the
    /// kernel's right impulse.
    fn render_at(
        hall: bool,
        c: [f32; 10],
        rate: u32,
        frames: usize,
        left: f32,
        right: bool,
    ) -> Vec<[f32; 2]> {
        const FMT: SampleFmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 2,
        };
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut input = vec![[0.0f32; 2]; frames];
        input[0][0] = left;
        if right {
            input[5][1] = 0.5;
        }
        let bytes = input
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let key = BlobKey {
            file: "impulse".into(),
            offset: 0,
            fmt: FMT,
        };
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(FMT, bytes)),
                frames as u64,
                std::slice::from_ref(&(0..frames as u64)),
            )
            .unwrap();
        let region = Region {
            mix: None,
            table: None,
            sample,
            start: 0,
            end: frames as u64,
            loops: Default::default(),
            reverse: false,
        };
        let mut plan = Plan::new(vec![Zone::new(region, 60, rate)], 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        let (wet, dry) = (c[8] * std::f32::consts::FRAC_PI_2).sin_cos();
        let v = [c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7], c[9]];
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Reverb(kontra_format_kontakt::reverb(i32::from(hall), v)),
            bypass: false,
            output: wet,
            dry,
        })];
        let mut e = Engine::new(Arc::new(plan), store.client(), rate);
        let note = HostNote {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: false,
        };
        let on = Timed {
            at: SampleTime(0),
            body: Event::NoteOn {
                note,
                velocity: 1.0,
                tune: 0.0,
            },
        };
        let mut out = vec![[0.0f32; 2]; frames];
        e.process(&mut out, &[on]);
        out
    }

    #[test]
    fn room_and_hall_match_the_native_kernel() {
        for (name, (hall, c, want)) in [
            ("room a", vectors::ROOM_A),
            ("hall a", vectors::HALL_A),
            ("room b", vectors::ROOM_B),
            ("hall b", vectors::HALL_B),
        ] {
            let got = render(hall, c);
            let peak = want.iter().flatten().fold(0f32, |m, v| m.max(v.abs()));
            let mut worst = 0f32;
            for ch in 0..2 {
                for (k, &w) in want[ch].iter().enumerate() {
                    worst = worst.max((got[k * 64][ch] - w).abs() / peak.max(1e-3));
                }
            }
            // The controls pass through physical units (ms, the Exp law), an
            // ulp off the native's own f32 arithmetic; Room B drifts most.
            assert!(worst <= 2e-5, "{name}: {worst:e} of peak");
        }
    }

    /// Schroeder T20 in seconds of the left output.
    fn t20(out: &[[f32; 2]], rate: u32) -> f32 {
        let mut tail: Vec<f32> = out.iter().rev().map(|f| f[0] * f[0]).collect();
        let mut sum = 0.0;
        for e in &mut tail {
            sum += *e;
            *e = sum;
        }
        tail.reverse();
        let at = |db: f32| {
            tail.iter()
                .position(|&e| 10.0 * (e / tail[0]).log10() < db)
                .unwrap()
        };
        (at(-25.0) - at(-5.0)) as f32 * 3.0 / rate as f32
    }

    /// Above 48 kHz the network runs at half (or a quarter) the host rate, so
    /// a 96 kHz tail lasts as long as a 48 kHz one, at the same level.
    #[test]
    fn a_96k_tail_matches_the_48k_one() {
        let c = [0.4, 0.5, 0.5, 0.0, 0.5, 0.0, 0.0, 0.0, 1.0, 0.5];
        for hall in [false, true] {
            let [(t48, e48), (t96, e96)] = [48_000, 96_000].map(|rate| {
                // One frame's impulse carries the same energy below 24 kHz at
                // either rate when its height scales with the rate.
                let out = render_at(
                    hall,
                    c,
                    rate,
                    rate as usize * 6,
                    rate as f32 / 96_000.0,
                    false,
                );
                let energy: f32 = out.iter().map(|f| f[0] * f[0]).sum();
                (t20(&out, rate), energy / rate as f32)
            });
            assert!(
                (t96 / t48 - 1.0).abs() < 0.03,
                "hall {hall}: T20 {t48} s at 48k, {t96} s at 96k"
            );
            let db = 10.0 * (e96 / e48).log10();
            assert!(db.abs() < 0.5, "hall {hall}: {db} dB per second");
        }
    }
}
