//! Single-library mode: a dedicated plugin/standalone pointing at one
//! instrument the user installed themselves.
//!
//! Configuration comes from `KONTRA_SINGLE` (a `.nki`/library folder or a
//! JSON file) or, outside tests, `~/.config/kontra-v3/single.json`. No
//! library content is embedded: only the path lives here, on the user's
//! machine.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

type Resolved = (Option<SingleConfig>, Option<String>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SingleConfig {
    /// Display name for the single-instrument window/title.
    pub name: String,
    /// The `.nki` (or snapshot) to load on a fresh instance.
    pub instrument: PathBuf,
    /// Library root to scan for its snapshots/presets.
    pub library: Option<PathBuf>,
    /// Keep the on-screen piano keyboard pinned along the bottom.
    pub keyboard: bool,
}

static RESOLVED: OnceLock<Resolved> = OnceLock::new();
static PROFILE: OnceLock<&'static str> = OnceLock::new();

/// A dedicated plugin identity's own config file under the config directory.
pub fn set_profile(file: &'static str) {
    let _ = PROFILE.set(file);
}

/// The process's single-library configuration, if any.
pub fn active() -> Option<&'static SingleConfig> {
    RESOLVED.get_or_init(discover).0.as_ref()
}

/// Why a requested single-library configuration could not be read, if any.
pub fn error() -> Option<&'static str> {
    RESOLVED.get_or_init(discover).1.as_deref()
}

fn arg_single() -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--single" {
            return args.next();
        }
        if let Some(value) = arg.strip_prefix("--single=") {
            return Some(value.to_owned());
        }
    }
    None
}

fn discover() -> Resolved {
    let direct = std::env::var_os("KONTRA_SINGLE")
        .map(|v| v.to_string_lossy().into_owned())
        .or_else(arg_single);
    if let Some(raw) = direct {
        let value = raw.trim();
        if value.is_empty() || matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "false")
        {
            return (None, None);
        }
        let path = Path::new(value);
        return match load(path) {
            Some(cfg) => (Some(cfg), None),
            None => (
                None,
                Some(format!(
                    "Cannot read single-library config: {}",
                    path.display()
                )),
            ),
        };
    }
    if cfg!(test) {
        return (None, None);
    }
    let Some(dir) = dirs::config_dir().map(|d| d.join("kontra-v3")) else {
        return (None, None);
    };
    if let Some(file) = PROFILE.get() {
        let path = dir.join(file);
        return if path.is_file() {
            match load(&path) {
                Some(cfg) => (Some(cfg), None),
                None => (
                    None,
                    Some(format!(
                        "Cannot read single-library config: {}",
                        path.display()
                    )),
                ),
            }
        } else {
            (
                None,
                Some(format!(
                    "Single-library config not found: {}",
                    path.display()
                )),
            )
        };
    }
    let path = dir.join("single.json");
    if path.is_file() {
        match load(&path) {
            Some(cfg) => (Some(cfg), None),
            None => (
                None,
                Some(format!(
                    "Cannot read single-library config: {}",
                    path.display()
                )),
            ),
        }
    } else {
        (None, None)
    }
}

/// Parse a direct instrument/library path or a small JSON config.
pub fn load(path: &Path) -> Option<SingleConfig> {
    if path.is_dir() {
        let instrument = find_instrument(path)?;
        let name = instrument.file_stem().map_or_else(
            || "KONTRA Single".into(),
            |s| s.to_string_lossy().into_owned(),
        );
        return Some(SingleConfig {
            name,
            instrument,
            library: Some(path.to_path_buf()),
            keyboard: false,
        });
    }
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        let text = std::fs::read_to_string(path).ok()?;
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        return parse_json(&text, base);
    }
    let instrument = prefer_existing(absolute(path));
    let library = library_root(&instrument).map(prefer_existing);
    let name = instrument.file_stem().map_or_else(
        || "KONTRA Single".into(),
        |s| s.to_string_lossy().into_owned(),
    );
    Some(SingleConfig {
        name,
        instrument,
        library,
        keyboard: false,
    })
}

/// If a config copied from another machine names `/home/<old>/…`, try the
/// same path under this machine's `$HOME` when the original doesn't exist.
fn rebase_home(path: &Path) -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let comps: Vec<_> = path.components().collect();
    let at = comps.iter().position(|c| c.as_os_str() == "home")?;
    let rest = comps.get(at + 2..)?;
    let mut out = home;
    for c in rest {
        out.push(c.as_os_str());
    }
    Some(out)
}

fn prefer_existing(path: PathBuf) -> PathBuf {
    if path.exists() {
        return path;
    }
    rebase_home(&path).filter(|p| p.exists()).unwrap_or(path)
}

fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn find_instrument(dir: &Path) -> Option<PathBuf> {
    let instruments = dir.join("Instruments");
    let mut folders = vec![if instruments.is_dir() {
        instruments
    } else {
        dir.to_path_buf()
    }];
    let mut found = None;
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nki"))
            {
                match &found {
                    Some(old) if old <= &path => {}
                    _ => found = Some(path),
                }
            }
        }
    }
    found
}

/// A library root from an instrument/snapshot path: the folder above
/// `Instruments`, or above `Snapshots`, otherwise the instrument's parent.
fn library_root(instrument: &Path) -> Option<PathBuf> {
    let parent = instrument.parent()?;
    // The folder above the nearest `Instruments` ancestor, however deep the kit sits.
    if let Some(lib) = parent.ancestors().find_map(|p| {
        p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("Instruments"))
            .then(|| p.parent().map(Path::to_path_buf))
            .flatten()
    }) {
        return Some(lib);
    }
    if let Some(lib) = instrument.ancestors().find_map(|p| {
        p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("Snapshots"))
            .then(|| p.parent().map(Path::to_path_buf))
            .flatten()
    }) {
        return Some(lib);
    }
    Some(parent.to_path_buf())
}

fn parse_json(text: &str, base: &Path) -> Option<SingleConfig> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    let string = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| object.get(*name).and_then(serde_json::Value::as_str))
            .map(ToOwned::to_owned)
    };
    let configured = string(&["instrument", "nki", "path"]);
    let lib =
        string(&["library", "library_folder", "root"]).map(|p| prefer_existing(resolve(&p, base)));
    let mut instrument = configured
        .as_deref()
        .map(|p| prefer_existing(resolve(p, base)));
    let library = lib.or_else(|| instrument.as_deref().and_then(library_root));
    if instrument.is_none()
        && let Some(lib) = &library
        && lib.is_dir()
    {
        instrument = find_instrument(lib);
    }
    let instrument = instrument?;
    let name = string(&["name", "title"]).unwrap_or_else(|| {
        instrument.file_stem().map_or_else(
            || "KONTRA Single".into(),
            |s| s.to_string_lossy().into_owned(),
        )
    });
    let keyboard = object
        .get("keyboard")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    Some(SingleConfig {
        name,
        instrument,
        library,
        keyboard,
    })
}

fn resolve(value: &str, base: &Path) -> PathBuf {
    let path = Path::new(value.trim());
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_instrument_and_library_from_json() {
        let cfg = parse_json(
            r#"{ "name": "My Kit", "instrument": "/libs/MyKit/Instruments/Kit.nki" }"#,
            Path::new("/tmp"),
        )
        .unwrap();
        assert_eq!(cfg.name, "My Kit");
        assert_eq!(cfg.instrument, Path::new("/libs/MyKit/Instruments/Kit.nki"));
        assert_eq!(cfg.library.as_deref(), Some(Path::new("/libs/MyKit")));
        assert!(!cfg.keyboard);
    }

    #[test]
    fn parses_keyboard_flag_from_json() {
        let cfg = parse_json(
            r#"{ "instrument": "/libs/MyKit/Instruments/Kit.nki", "keyboard": true }"#,
            Path::new("/tmp"),
        )
        .unwrap();
        assert!(cfg.keyboard);
    }

    #[test]
    fn detects_a_library_folder_and_instrument() {
        let dir = std::env::temp_dir().join(format!("kontra-single-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Instruments")).unwrap();
        std::fs::write(dir.join("Instruments/Kit.nki"), b"x").unwrap();
        let cfg = load(&dir).unwrap();
        assert_eq!(cfg.library.as_deref(), Some(dir.as_path()));
        assert_eq!(cfg.instrument, dir.join("Instruments/Kit.nki"));
        let direct = load(&dir.join("Instruments/Kit.nki")).unwrap();
        assert_eq!(direct.library.as_deref(), Some(dir.as_path()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keeps_a_missing_configured_instrument_and_decodes_json_escapes() {
        let cfg = parse_json(
            r#"{ "instrument": "/libs/MyKit/Instruments/Missing.nki", "library": "/libs/MyKit" }"#,
            Path::new("/tmp"),
        )
        .unwrap();
        assert_eq!(
            cfg.instrument,
            Path::new("/libs/MyKit/Instruments/Missing.nki")
        );
        let cfg = parse_json(
            r#"{ "instrument": "/libs/MyKit/Instruments/Caf\u00e9.nki" }"#,
            Path::new("/tmp"),
        )
        .unwrap();
        assert_eq!(
            cfg.instrument,
            Path::new("/libs/MyKit/Instruments/Caf\u{e9}.nki")
        );
    }

    #[test]
    fn library_root_uses_a_nested_instruments_ancestor() {
        let root = library_root(Path::new("/libs/Kit/Instruments/Drums/Kit.nki"));
        assert_eq!(root.as_deref(), Some(Path::new("/libs/Kit")));
    }

    #[test]
    fn resolves_relative_json_paths_against_the_config() {
        let cfg = parse_json(
            r#"{ "instrument": "MyKit/Instruments/Kit.nki", "library": "MyKit" }"#,
            Path::new("/home/me/.config/kontra-v3"),
        )
        .unwrap();
        assert_eq!(
            cfg.instrument,
            Path::new("/home/me/.config/kontra-v3/MyKit/Instruments/Kit.nki")
        );
        assert_eq!(
            cfg.library.as_deref(),
            Some(Path::new("/home/me/.config/kontra-v3/MyKit"))
        );
    }
}
