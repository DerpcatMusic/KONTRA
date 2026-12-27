//! `kontra-inspect`: what an instrument loads, plays and drops, as data, on
//! the engine the plugin ships (no plugin, no window).
//!
//! ```sh
//! kontra-inspect load <instrument> [--json FILE|-]
//! kontra-inspect script <instrument> [--slot N [--base CELL]]   # script slots, or one slot's source
//! kontra-inspect law [NAME]
//! kontra-inspect play <instrument> [--scenario user|FILE] [--oracle]  # KONTRA_INSPECT_WAV=FILE writes the render
//! ```
//!
//! `<instrument>` is a Kontakt instrument or a UVI program as
//! `bank.ufs/Presets/Name.uvip`. A one-page summary goes to stdout; `--json FILE`
//! writes full JSON to `FILE`, and `--json -` writes pure JSON to stdout
//! (suppressing the human summary). Exit 2 on a usage or load error.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail, ensure};

mod bands;
mod laws;
mod load;
mod midi;
mod migrate;
mod oracle;
mod play;
mod routes;
mod scenario;
mod trace_output;
mod ui;

/// The engine's sample rate for every subcommand.
const RATE: u32 = 48_000;

const USAGE: &str = "\
usage: kontra-inspect <command> [args]
  law [NAME]
  programs <bank.ufs|multi.nkm>
  script <instrument> [--slot N [--base CELL]]
  load <instrument> [--json FILE|-]
  ui <instrument> [--lean] [--seconds SEC] [--json FILE|-]
  play <instrument> [--scenario user|FILE] [--fresh-state] [--oracle] [--lean] [--seconds SEC] [--json FILE|-]
  migrate-chunk <chunk.nkm> [--root DIR]... [--index FILE] [--out-state FILE]
  migrate-batch <manifest.json> [--root DIR]... [--index FILE]

env:
  KONTRA_INSPECT_DUMP=DIR          dump loaded script sources & modules to DIR
  KONTRA_INSPECT_LEAN=1            omit play traces & per-block JSON (same as play --lean)
  KONTRA_INSPECT_WAV=FILE          write rendered audio WAV for play
  KONTRA_INSPECT_UI_LIST=1         list UI controls and target values without moving them
  KONTRA_INSPECT_UI_LEAN=1         keep UI verdicts without move traces (same as ui --lean)
  KONTRA_INSPECT_UI_SECONDS=SEC    stop UI control sweep after SEC seconds (same as ui --seconds)";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("kontra-inspect: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().context(USAGE)?;
    if matches!(command.as_str(), "--help" | "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    if command == "programs" {
        let bank = args.next().context(USAGE)?;
        let bank = std::path::Path::new(&bank);
        // A multi's parts as `<slot>`, a UFS bank's programs by path.
        if bank
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("nkm"))
        {
            for part in kontra_host::instrument::multi_parts(bank)? {
                println!("{}", part.file_name().unwrap_or_default().to_string_lossy());
            }
            return Ok(());
        }
        for program in kontra_format_uvi::programs(bank)? {
            println!("{program}");
        }
        return Ok(());
    }
    if command == "script" {
        let (mut path, mut slot, mut base) = (None, None, None::<u32>);
        while let Some(a) = args.next() {
            match a.as_str() {
                "--base" => {
                    base = Some(args.next().context("--base needs a cell")?.parse::<u32>()?)
                }
                "--slot" => {
                    slot = Some(
                        args.next()
                            .context("--slot needs a number")?
                            .parse::<usize>()?,
                    );
                }
                _ if a.starts_with('-') => bail!("unknown option {a}\n{USAGE}"),
                _ => path = Some(PathBuf::from(a)),
            }
        }
        let path = path.context(USAGE)?;
        let instrument = kontra_host::instrument::read_timed(&path)
            .map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?
            .0;
        for s in &instrument.scripts {
            match slot {
                None => println!("{}\t{}\t{} bytes", s.slot, s.name, s.source.len()),
                Some(n) if n == s.slot => match base {
                    // The array a fault names (`first_out_of_range`'s first field).
                    Some(b) => {
                        let script = kontra_ksp::compile(&s.source, &[])?;
                        for v in script.variables.iter().filter(|v| {
                            matches!(v.cells, kontra_ksp::Cells::Int { base, .. } | kontra_ksp::Cells::Real { base, .. } | kontra_ksp::Cells::Text { base, .. } if base == b)
                        }) {
                            println!("{}\t{:?}", v.name, v.cells);
                        }
                    }
                    None => print!("{}", s.source),
                },
                Some(_) => {}
            }
        }
        return Ok(());
    }
    if command == "migrate-chunk" {
        return migrate::run_chunk(&mut args);
    }
    if command == "migrate-batch" {
        return migrate::run_batch(&mut args);
    }
    if command == "law" {
        let name = args.next();
        match name.as_deref() {
            Some("--help" | "-h") => println!("{USAGE}"),
            Some(a) if a.starts_with('-') => bail!("unknown option {a}\n{USAGE}"),
            _ => {
                if let Some(extra) = args.next() {
                    bail!("unexpected argument {extra}\n{USAGE}");
                }
                print!("{}", laws::run(name.as_deref())?);
            }
        }
        return Ok(());
    }
    let opts = parse_instrument_opts(&command, args)?;
    if opts.show_help {
        println!("{USAGE}");
        return Ok(());
    }
    if opts.lean {
        match command.as_str() {
            "ui" => set_startup_env("KONTRA_INSPECT_UI_LEAN", "1"),
            "play" => set_startup_env("KONTRA_INSPECT_LEAN", "1"),
            _ => {}
        }
    }
    if let Some(secs) = opts.seconds {
        let rounded = secs.ceil().max(1.0) as u64;
        set_startup_env("KONTRA_INSPECT_UI_SECONDS", &rounded.to_string());
    }
    let path = opts.path.context(USAGE)?;
    let json = opts.json;
    let scenario = opts.scenario;
    let oracle = opts.oracle;
    let fresh = opts.fresh;
    let (report, summary) = match command.as_str() {
        "load" => load::run(&path)?,
        "play" if fresh => fresh_play(&path, oracle)?,
        "play" => play::run(&path, &scenario, oracle)?,
        "ui" => ui::run(&path)?,
        other => bail!("unknown command {other}\n{USAGE}"),
    };
    emit_output(
        &report,
        &summary,
        json.as_deref(),
        &mut std::io::stdout().lock(),
    )?;
    ensure!(
        report
            .get("result")
            .and_then(|r| r.get("render_complete"))
            .and_then(serde_json::Value::as_bool)
            != Some(false),
        "inspection incomplete: see report for UI, trace, or render errors"
    );
    if oracle && fresh {
        ensure!(
            report
                .get("result")
                .and_then(|r| r.get("oracle_complete"))
                .and_then(serde_json::Value::as_bool)
                == Some(true),
            "oracle comparison unavailable: see segment reports"
        );
    }
    if oracle && !fresh {
        let status = report
            .get("result")
            .and_then(|r| r.get("oracle"))
            .and_then(|r| r.get("status"))
            .and_then(serde_json::Value::as_str);
        ensure!(
            status == Some("ok"),
            "oracle comparison unavailable: see report for the reason"
        );
    }
    Ok(())
}

/// Parsed CLI options for `load`, `ui`, and `play`.
struct InstrumentOpts {
    path: Option<PathBuf>,
    json: Option<PathBuf>,
    scenario: String,
    oracle: bool,
    fresh: bool,
    lean: bool,
    seconds: Option<f64>,
    show_help: bool,
}

fn parse_instrument_opts(
    command: &str,
    mut args: impl Iterator<Item = String>,
) -> Result<InstrumentOpts> {
    let mut opts = InstrumentOpts {
        path: None,
        json: None,
        scenario: String::from("user"),
        oracle: false,
        fresh: false,
        lean: false,
        seconds: None,
        show_help: false,
    };
    while let Some(a) = args.next() {
        match a.as_str() {
            "--oracle" => opts.oracle = true,
            "--fresh-state" => opts.fresh = true,
            "--lean" => opts.lean = true,
            "--seconds" => {
                let raw = args.next().context("--seconds needs a number")?;
                let secs: f64 = raw
                    .parse()
                    .with_context(|| format!("invalid --seconds value {raw:?}"))?;
                ensure!(
                    secs.is_finite() && secs > 0.0,
                    "--seconds must be a positive finite number, got {raw:?}"
                );
                opts.seconds = Some(secs);
            }
            "--scenario" => opts.scenario = args.next().context("--scenario needs a value")?,
            "--json" => {
                opts.json = Some(PathBuf::from(args.next().context("--json needs a file")?));
            }
            "--help" | "-h" => {
                opts.show_help = true;
                return Ok(opts);
            }
            _ if a.starts_with('-') => bail!("unknown option {a}\n{USAGE}"),
            _ if opts.path.is_none() => opts.path = Some(PathBuf::from(a)),
            _ => bail!("unexpected argument {a}\n{USAGE}"),
        }
    }
    ensure!(
        !opts.oracle || command == "play",
        "--oracle is only available for play"
    );
    ensure!(
        !opts.fresh || (command == "play" && opts.scenario == "user"),
        "--fresh-state requires play --scenario user"
    );
    ensure!(
        !opts.lean || matches!(command, "ui" | "play"),
        "--lean is only available for ui and play"
    );
    ensure!(
        opts.seconds.is_none() || matches!(command, "ui" | "play"),
        "--seconds is only available for ui and play"
    );
    Ok(opts)
}

#[expect(
    unsafe_code,
    reason = "single-threaded CLI startup before any worker threads are spawned"
)]
fn set_startup_env(key: &str, value: &str) {
    // SAFETY: called only once during single-threaded CLI option parsing in
    // `run()` before any engine, stream store, or background thread is created.
    unsafe {
        std::env::set_var(key, value);
    }
}

fn fresh_play(path: &std::path::Path, oracle: bool) -> Result<(serde_json::Value, String)> {
    let mut segments = Vec::new();
    let mut summary = String::from("Fresh-state segments (first-onset alignment):\n");
    let mut complete = true;
    let mut oracle_complete = true;
    for part in 0..6 {
        let (report, text) = play::segment(path, part, oracle)?;
        let result = report.get("result");
        complete &= result
            .and_then(|v| v.get("render_complete"))
            .and_then(serde_json::Value::as_bool)
            == Some(true);
        oracle_complete &= !oracle
            || result
                .and_then(|v| v.get("oracle"))
                .and_then(|v| v.get("status"))
                .and_then(serde_json::Value::as_str)
                == Some("ok");
        summary.push_str(&text);
        segments.push(report);
    }
    Ok((
        serde_json::json!({"schema_version":1, "command":"play", "engine":"v3", "instrument":path,
        "result":{"scenario":"user", "fresh_state":true, "segments":segments, "render_complete":complete, "oracle_complete":oracle_complete}}),
        summary,
    ))
}

/// Emits either the human summary (plus optional JSON file) or pure JSON to
/// `stdout` when `json == Some("-")`.
fn emit_output(
    report: &serde_json::Value,
    summary: &str,
    json: Option<&Path>,
    stdout: &mut impl Write,
) -> Result<()> {
    if let Some(dest) = json {
        let text = serde_json::to_string_pretty(report)?;
        if dest == Path::new("-") {
            writeln!(stdout, "{text}")?;
            return Ok(());
        }
        write!(stdout, "{summary}")?;
        std::fs::write(dest, text).with_context(|| format!("writing {}", dest.display()))?;
    } else {
        write!(stdout, "{summary}")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_dash_writes_clean_json_to_stdout_without_summary() {
        let report = serde_json::json!({"schema_version": 1, "command": "load", "ok": true});
        let mut buf = Vec::new();
        emit_output(&report, "human summary\n", Some(Path::new("-")), &mut buf)
            .expect("emit --json -");
        let out = String::from_utf8(buf).expect("utf8");
        assert!(
            !out.contains("human summary"),
            "human summary must be suppressed for --json -: {out}"
        );
        let parsed: serde_json::Value =
            serde_json::from_str(&out).expect("stdout must be valid JSON");
        assert_eq!(parsed, report);
    }

    #[test]
    fn json_file_writes_summary_to_stdout_and_json_to_file() {
        let report = serde_json::json!({"schema_version": 1, "command": "load"});
        let path = std::env::temp_dir().join(format!(
            "kontra-inspect-json-test-{}.json",
            std::process::id()
        ));
        let mut buf = Vec::new();
        emit_output(&report, "human summary\n", Some(&path), &mut buf).expect("emit --json file");
        assert_eq!(String::from_utf8(buf).expect("utf8"), "human summary\n");
        let file_text = std::fs::read_to_string(&path).expect("read json file");
        let _ = std::fs::remove_file(&path);
        let parsed: serde_json::Value = serde_json::from_str(&file_text).expect("valid JSON");
        assert_eq!(parsed, report);
    }

    #[test]
    fn usage_documents_script_and_inspect_env_vars() {
        for needle in [
            "script <instrument>",
            "--lean",
            "--seconds",
            "KONTRA_INSPECT_DUMP",
            "KONTRA_INSPECT_UI_LIST",
            "KONTRA_INSPECT_UI_LEAN",
            "KONTRA_INSPECT_UI_SECONDS",
        ] {
            assert!(
                USAGE.contains(needle),
                "USAGE must document {needle:?}:\n{USAGE}"
            );
        }
    }

    #[test]
    fn parse_instrument_opts_accepts_lean_and_seconds_for_ui_and_play() {
        let ui = parse_instrument_opts(
            "ui",
            ["inst.uvip", "--lean", "--seconds", "12.5"]
                .into_iter()
                .map(str::to_owned),
        )
        .expect("ui --lean --seconds");
        assert!(ui.lean);
        assert_eq!(ui.seconds, Some(12.5));
        assert_eq!(ui.path, Some(PathBuf::from("inst.uvip")));

        let play = parse_instrument_opts(
            "play",
            ["inst.uvip", "--lean", "--seconds", "5"]
                .into_iter()
                .map(str::to_owned),
        )
        .expect("play --lean --seconds");
        assert!(play.lean);
        assert_eq!(play.seconds, Some(5.0));

        assert!(
            parse_instrument_opts(
                "load",
                ["inst.uvip", "--lean"].into_iter().map(str::to_owned)
            )
            .is_err(),
            "--lean must be rejected for load"
        );
        assert!(
            parse_instrument_opts(
                "ui",
                ["inst.uvip", "--seconds", "-1"]
                    .into_iter()
                    .map(str::to_owned)
            )
            .is_err(),
            "negative --seconds must be rejected"
        );
    }
}
