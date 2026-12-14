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

fn main() {
    let env_bus_layout_set = std::env::var_os("MOOSE_STANDALONE_BUS_LAYOUT").is_some();
    let args = standalone_args(std::env::args(), env_bus_layout_set);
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
    fn respects_env_bus_layout_override() {
        let args = standalone_args(["kontra".to_owned()], true);
        assert_eq!(args, vec!["kontra"]);
    }
}
