//! KONTRA as an app of its own: the plugin and its editor in a window, with
//! audio and MIDI from the system (moose-standalone). `--help` lists the
//! device and buffer options.

fn standalone_args(
    args: impl IntoIterator<Item = String>,
    env_bus_layout_set: bool,
) -> Vec<String> {
    let mut args = args.into_iter().collect::<Vec<_>>();
    let has_layout = env_bus_layout_set
        || args
            .iter()
            .any(|arg| arg == "--bus-layout" || arg.starts_with("--bus-layout="));
    if !has_layout {
        args.push("--bus-layout".to_owned());
        args.push(kontra_plugin::STANDALONE_BUS_LAYOUT.to_string());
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
    let (args, _single) = take_single_arg(std::env::args().collect());
    let args = standalone_args(args, env_bus_layout_set);
    moose_standalone::run_with_args::<kontra_plugin::PluginShell, _>(
        moose_standalone::Defaults::default(),
        args,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_stereo_bus_layout_when_unset() {
        let args = standalone_args(["kontra".to_owned()], false);
        assert_eq!(
            args,
            vec![
                "kontra".to_owned(),
                "--bus-layout".to_owned(),
                kontra_plugin::STANDALONE_BUS_LAYOUT.to_string(),
            ]
        );
    }

    #[test]
    fn preserves_explicit_cli_bus_layout() {
        let args = standalone_args(
            [
                "kontra".to_owned(),
                "--bus-layout".to_owned(),
                "0".to_owned(),
            ],
            false,
        );
        assert_eq!(args, vec!["kontra", "--bus-layout", "0"]);

        let eq = standalone_args(["kontra".to_owned(), "--bus-layout=0".to_owned()], false);
        assert_eq!(eq, vec!["kontra", "--bus-layout=0"]);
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
        let (args, single) = take_single_arg(vec!["kontra".to_owned(), "--single=cfg.json".to_owned()]);
        assert_eq!(args, vec!["kontra"]);
        assert_eq!(single.as_deref(), Some("cfg.json"));
    }

    #[test]
    fn respects_env_bus_layout_override() {
        let args = standalone_args(["kontra".to_owned()], true);
        assert_eq!(args, vec!["kontra"]);
    }
}
