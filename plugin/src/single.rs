//! Single-library mode: a dedicated plugin/standalone pointing at one
//! instrument the user installed themselves.
//!
//! Configuration comes from `KONTRA_SINGLE` (a `.nki`/library folder or a
//! JSON file) or, outside tests, `~/.config/kontra-v3/single.json`. No
//! library content is embedded: only the path lives here, on the user's
//! machine.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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

static ACTIVE: OnceLock<Option<SingleConfig>> = OnceLock::new();
static PROFILE: OnceLock<&'static str> = OnceLock::new();

/// A dedicated plugin identity's own config file under the config directory.
pub fn set_profile(file: &'static str) {
    let _ = PROFILE.set(file);
}

/// The process's single-library configuration, if any.
pub fn active() -> Option<&'static SingleConfig> {
    ACTIVE.get_or_init(discover).as_ref()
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

fn discover() -> Option<SingleConfig> {
    let direct = std::env::var_os("KONTRA_SINGLE")
        .map(|v| v.to_string_lossy().into_owned())
        .or_else(arg_single);
    if let Some(raw) = direct {
        let value = raw.trim();
        if value.is_empty() || matches!(value.to_ascii_lowercase().as_str(), "0" | "off" | "false") {
            return None;
        }
        let path = Path::new(value);
        return load(path).or_else(|| {
            eprintln!("KONTRA_SINGLE: cannot read {}", path.display());
            None
        });
    }
    if cfg!(test) {
        return None;
    }
    let dir = dirs::config_dir()?.join("kontra-v3");
    if let Some(file) = PROFILE.get() {
        let path = dir.join(file);
        return path.is_file().then(|| load(&path)).flatten();
    }
    let path = dir.join("single.json");
    if path.is_file() { load(&path) } else { None }
}

/// Parse a direct instrument/library path or a small JSON config.
pub fn load(path: &Path) -> Option<SingleConfig> {
    if path.is_dir() {
        let instrument = find_instrument(path)?;
        let name = instrument
            .file_stem()
            .map_or_else(|| "KONTRA Single".into(), |s| s.to_string_lossy().into_owned());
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
    let name = instrument
        .file_stem()
        .map_or_else(|| "KONTRA Single".into(), |s| s.to_string_lossy().into_owned());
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
    let at = comps
        .iter()
        .position(|c| c.as_os_str() == "home")?;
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
    rebase_home(&path)
        .filter(|p| p.exists())
        .unwrap_or(path)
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
    let mut folders = vec![if instruments.is_dir() { instruments } else { dir.to_path_buf() }];
    let mut found = None;
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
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
    if parent
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("Instruments"))
    {
        return parent.parent().map(Path::to_path_buf);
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
    let field = |names: &[&str]| names.iter().find_map(|name| json_string(text, name));
    let instrument = field(&["instrument", "nki", "path"])?;
    let mut instrument = prefer_existing(resolve(&instrument, base));
    let lib = field(&["library", "library_folder", "root"])
        .map(|p| prefer_existing(resolve(&p, base)));
    let mut library = lib.or_else(|| library_root(&instrument));
    if !instrument.is_file()
        && let Some(lib) = &library
        && lib.is_dir()
        && let Some(found) = find_instrument(lib)
    {
        instrument = found;
        library = Some(lib.clone());
    }
    let name = field(&["name", "title"]).unwrap_or_else(|| {
        instrument
            .file_stem()
            .map_or_else(|| "KONTRA Single".into(), |s| s.to_string_lossy().into_owned())
    });
    Some(SingleConfig {
        name,
        instrument,
        library,
        keyboard: json_bool(text, "keyboard").unwrap_or(false),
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

/// A JSON boolean field `key` (flat object).
fn json_bool(text: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\"");
    let mut from = 0;
    while let Some(at) = text[from..].find(&needle) {
        let after_key = from + at + needle.len();
        let rest = text[after_key..].trim_start();
        from = after_key;
        let Some(rest) = rest.strip_prefix(':') else {
            continue;
        };
        let rest = rest.trim_start();
        if rest.starts_with("true") {
            return Some(true);
        }
        if rest.starts_with("false") {
            return Some(false);
        }
        return None;
    }
    None
}

/// A JSON string field `key` (flat object; escaped quotes/backslashes supported).
fn json_string(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut from = 0;
    while let Some(at) = text[from..].find(&needle) {
        let after_key = from + at + needle.len();
        let rest = text[after_key..].trim_start();
        let Some(rest) = rest.strip_prefix(':') else {
            from = after_key;
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('"') else {
            return None;
        };
        let mut out = String::new();
        let mut chars = rest.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some(out),
                '\\' => match chars.next()? {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => out.push(other),
                },
                c => out.push(c),
            }
        }
        return None;
    }
    None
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
