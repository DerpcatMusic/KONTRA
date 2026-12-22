//! KONTRA as an app of its own: the plugin and its editor in a window, with
//! audio and MIDI from the system (moose-standalone). `--help` lists the
//! device and buffer options.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn has_flag(args: &[String], flag: &str) -> bool {
    let prefix = format!("{flag}=");
    args.iter()
        .any(|arg| arg == flag || arg.starts_with(&prefix))
}

fn standalone_args(
    args: impl IntoIterator<Item = String>,
    env_bus_layout_set: bool,
    env_sample_rate_set: bool,
    env_buffer_set: bool,
) -> Vec<String> {
    let mut args = args.into_iter().collect::<Vec<_>>();
    let has_layout = env_bus_layout_set || has_flag(&args, "--bus-layout");
    if !has_layout {
        args.push("--bus-layout".to_owned());
        args.push(kontra_plugin::STANDALONE_BUS_LAYOUT.to_string());
    }
    // Match the usual Linux/PipeWire 48 kHz graph and give the desktop
    // standalone some headroom over its 512-frame default; explicit CLI
    // flags or MOOSE_STANDALONE_* env still win.
    if !env_sample_rate_set && !has_flag(&args, "--sample-rate") {
        args.push("--sample-rate".to_owned());
        args.push("48000".to_owned());
    }
    if !env_buffer_set && !has_flag(&args, "--buffer") {
        args.push("--buffer".to_owned());
        args.push("1024".to_owned());
    }
    args
}

fn take_single_arg(args: Vec<String>) -> (Vec<String>, Option<String>) {
    let mut out = Vec::with_capacity(args.len());
    let mut single = None;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--single" {
            single = iter.next();
        } else if let Some(value) = arg.strip_prefix("--single=") {
            single = Some(value.to_owned());
        } else {
            out.push(arg);
        }
    }
    (out, single)
}

/// moose-baseview pins its image by looking up the loader's `dli_fname`;
/// when the app is launched by bare command name from `PATH` that is just
/// `kontra`, which cannot be stat'ed from the current directory and fails
/// with "Could not pin X11 editor image". Re-exec once through the resolved
/// absolute executable path so the loader sees a real file.
#[cfg(unix)]
fn ensure_absolute_argv0() {
    use std::os::unix::process::CommandExt;
    let Some(arg0) = std::env::args_os().next() else {
        return;
    };
    if std::path::Path::new(&arg0).is_absolute() {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(&exe)
            .args(std::env::args_os().skip(1))
            .exec();
    }
}

#[cfg(not(unix))]
fn ensure_absolute_argv0() {}

fn main() {
    ensure_absolute_argv0();
    let env_bus_layout_set = std::env::var_os("MOOSE_STANDALONE_BUS_LAYOUT").is_some();
    let env_sample_rate_set = std::env::var_os("MOOSE_STANDALONE_SAMPLE_RATE").is_some();
    let env_buffer_set = std::env::var_os("MOOSE_STANDALONE_BUFFER").is_some();
    let (args, _single) = take_single_arg(std::env::args().collect());
    let args = standalone_args(
        args,
        env_bus_layout_set,
        env_sample_rate_set,
        env_buffer_set,
    );
    moose_standalone::run_with_args::<kontra_plugin::PluginShell, _>(
        moose_standalone::Defaults::default(),
        args,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_stereo_bus_layout_48k_and_1024_when_unset() {
        let args = standalone_args(["kontra".to_owned()], false, false, false);
        assert_eq!(
            args,
            vec![
                "kontra".to_owned(),
                "--bus-layout".to_owned(),
                kontra_plugin::STANDALONE_BUS_LAYOUT.to_string(),
                "--sample-rate".to_owned(),
                "48000".to_owned(),
                "--buffer".to_owned(),
                "1024".to_owned(),
            ]
        );
    }

    #[test]
    fn preserves_explicit_cli_bus_layout_rate_and_buffer() {
        let args = standalone_args(
            [
                "kontra".to_owned(),
                "--bus-layout".to_owned(),
                "0".to_owned(),
                "--sample-rate".to_owned(),
                "44100".to_owned(),
                "--buffer=512".to_owned(),
            ],
            false,
            false,
            false,
        );
        assert_eq!(
            args,
            vec![
                "kontra",
                "--bus-layout",
                "0",
                "--sample-rate",
                "44100",
                "--buffer=512"
            ]
        );

        let eq = standalone_args(
            [
                "kontra".to_owned(),
                "--bus-layout=0".to_owned(),
                "--buffer".to_owned(),
                "256".to_owned(),
            ],
            false,
            true,
            false,
        );
        assert_eq!(eq, vec!["kontra", "--bus-layout=0", "--buffer", "256"]);
    }

    #[test]
    fn extracts_single_option_before_moose_args() {
        let (args, single) = take_single_arg(vec![
            "kontra".to_owned(),
            "--single".to_owned(),
            "/libs/Kit.nki".to_owned(),
            "--headless".to_owned(),
        ]);
        assert_eq!(args, vec!["kontra", "--headless"]);
        assert_eq!(single.as_deref(), Some("/libs/Kit.nki"));
        let (args, single) =
            take_single_arg(vec!["kontra".to_owned(), "--single=cfg.json".to_owned()]);
        assert_eq!(args, vec!["kontra"]);
        assert_eq!(single.as_deref(), Some("cfg.json"));
    }

    #[test]
    fn respects_env_overrides() {
        let args = standalone_args(["kontra".to_owned()], true, true, true);
        assert_eq!(args, vec!["kontra"]);
    }
}
