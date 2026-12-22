//! User presets saved as `<folder>/<library>/<name>.kontra` under KONTRA's
//! presets folder, written atomically via temp files and scoped strictly to
//! `.kontra` files inside the presets directory.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// One convolution a script loaded with a library response.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlotResponse {
    pub rack: SavedRack,
    pub slot: u8,
    pub name: String,
}

/// One slot a script loaded with an effect type.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SlotType {
    pub rack: SavedRack,
    pub slot: u8,
    pub ty: u16,
}

/// An effect rack of an instrument, as a file names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SavedRack {
    Group(u32),
    Inserts,
    Sends,
    Main,
    Bus(u8),
    MainBus,
}

/// One edit the player made in a part's mixer, as a file names it: a bus's
/// fader, pan, send, mute or solo, or an effect slot's bypass, send level or
/// removal. Each holds the value it set, so putting it twice puts it once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MixerEdit {
    /// Linear gain of IR bus `bus`.
    Volume {
        bus: u16,
        gain: f32,
    },
    /// Balance of IR bus `bus`, -1..=1.
    Pan {
        bus: u16,
        pan: f32,
    },
    /// Linear level of send `send` of IR bus `bus`.
    BusSend {
        bus: u16,
        send: u8,
        level: f32,
    },
    Mute {
        bus: u16,
        on: bool,
    },
    Solo {
        bus: u16,
        on: bool,
    },
    /// IR bus `bus` plays on stem `output` (0 the main).
    Output {
        bus: u16,
        output: u8,
    },
    /// IR bus `bus` mono-sum processing mode (`true` = mono, `false` = stereo).
    Mode {
        bus: u16,
        mono: bool,
    },
    Bypass {
        rack: SavedRack,
        slot: u8,
        on: bool,
    },
    /// Linear level of send `send` of the send-levels effect in the slot.
    SlotSend {
        rack: SavedRack,
        slot: u8,
        send: u8,
        level: f32,
    },
    /// Normalized knob parameter value (`0..=1`) on an insert slot.
    SlotParam {
        rack: SavedRack,
        slot: u8,
        param: u16,
        norm: f32,
    },
    /// The slot holds no effect.
    Empty {
        rack: SavedRack,
        slot: u8,
    },
    /// The slot holds the default unit of the effect kind named `kind` (the
    /// mixer's neutral kind names, the same for every format).
    Kind {
        rack: SavedRack,
        slot: u8,
        kind: String,
    },
}

impl MixerEdit {
    /// The effect slot the edit is in, if any.
    #[must_use]
    pub fn slot(&self) -> Option<(SavedRack, u8)> {
        match *self {
            Self::Bypass { rack, slot, .. }
            | Self::SlotSend { rack, slot, .. }
            | Self::SlotParam { rack, slot, .. }
            | Self::Empty { rack, slot }
            | Self::Kind { rack, slot, .. } => Some((rack, slot)),
            _ => None,
        }
    }

    /// Whether `other` sets what this edit sets, so it replaces it.
    #[must_use]
    pub fn same_place(&self, other: &Self) -> bool {
        use MixerEdit as E;
        match (self, other) {
            (E::Volume { bus: a, .. }, E::Volume { bus: b, .. })
            | (E::Pan { bus: a, .. }, E::Pan { bus: b, .. })
            | (E::Mute { bus: a, .. }, E::Mute { bus: b, .. })
            | (E::Solo { bus: a, .. }, E::Solo { bus: b, .. })
            | (E::Output { bus: a, .. }, E::Output { bus: b, .. })
            | (E::Mode { bus: a, .. }, E::Mode { bus: b, .. }) => a == b,
            (
                E::BusSend {
                    bus: a, send: x, ..
                },
                E::BusSend {
                    bus: b, send: y, ..
                },
            ) => (a, x) == (b, y),
            (E::SlotSend { send: x, .. }, E::SlotSend { send: y, .. }) => {
                self.slot() == other.slot() && x == y
            }
            (E::SlotParam { param: x, .. }, E::SlotParam { param: y, .. }) => {
                self.slot() == other.slot() && x == y
            }
            (E::Bypass { .. }, E::Bypass { .. })
            | (E::Empty { .. } | E::Kind { .. }, E::Empty { .. } | E::Kind { .. }) => {
                self.slot() == other.slot()
            }
            _ => false,
        }
    }
}

pub const EXTENSION: &str = "kontra";
pub const VERSION: u32 = 1;
const LIMIT: u64 = 16 << 20;

/// A user preset: base instrument, per-script values, and post-init slot overrides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserPreset {
    pub version: u32,
    pub base: PathBuf,
    pub scripts: Vec<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slot_types: Vec<SlotType>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slot_responses: Vec<SlotResponse>,
    /// The player's mixer edits, put back after the instrument loads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mixer: Vec<MixerEdit>,
    /// Load-time options the base is translated with (a drum kit's swaps,
    /// `drum.<position>` = piece), as a project's part keeps them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub load_overrides: BTreeMap<String, String>,
}

/// KONTRA's presets folder.
#[must_use]
pub fn folder() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("kontra/presets"))
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what)
}

fn plain(name: &str) -> io::Result<&str> {
    let odd = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
    if name.is_empty() || name.starts_with('.') || name != name.trim() || name.contains(odd) {
        Err(invalid("preset name"))
    } else {
        Ok(name)
    }
}

/// Whether a save may replace a preset of the same name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overwrite {
    Create,
    Replace,
}

/// Whether `path` names a user preset file, by its extension in any case.
#[must_use]
pub fn ours(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

fn library_dir(folder: &Path, library: &str) -> io::Result<PathBuf> {
    let mut name = String::new();
    for (at, c) in library.trim().chars().enumerate() {
        if c.is_control() || r#"/\:*?"<>|%"#.contains(c) || (at == 0 && c == '.') {
            for b in c.encode_utf8(&mut [0; 4]).bytes() {
                name.push_str(&format!("%{b:02X}"));
            }
        } else {
            name.push(c);
        }
    }
    if name.is_empty() {
        Err(invalid("library name"))
    } else {
        Ok(folder.join(name))
    }
}

/// Exclusively creates `path`, writes and syncs `bytes`, removing `path` on error.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = std::fs::File::create_new(path)?;
    let done = file.write_all(bytes).and_then(|()| file.sync_all());
    if done.is_err() {
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    done
}

fn written(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    static SAVES: AtomicU64 = AtomicU64::new(0);
    let n = SAVES.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(".{name}.{}.{n}.tmp", std::process::id()));
    write_new(&temp, bytes).map(|()| temp)
}

/// Hard-links `temp` to `path`, falling back to exclusive creation on filesystems without links.
fn created(
    temp: &Path,
    path: &Path,
    bytes: &[u8],
    link: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    match link(temp, path) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => write_new(path, bytes),
        linked => linked,
    }
}

/// Writes `preset` as `name` of `library`; returns its path.
///
/// # Errors
/// `AlreadyExists` when creating over a preset of that name, or on invalid name / size / I/O error.
pub fn save(
    folder: &Path,
    library: &str,
    name: &str,
    preset: &UserPreset,
    overwrite: Overwrite,
) -> io::Result<PathBuf> {
    let dir = library_dir(folder, library)?;
    let name = plain(name)?;
    let bytes = serde_json::to_vec_pretty(preset).map_err(io::Error::other)?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > LIMIT) {
        return Err(invalid("preset larger than a preset file may be"));
    }
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{name}.{EXTENSION}"));
    let temp = written(&dir, name, &bytes)?;
    let placed = match overwrite {
        Overwrite::Create => created(&temp, &path, &bytes, |from, to| {
            std::fs::hard_link(from, to)
        }),
        Overwrite::Replace => std::fs::rename(&temp, &path),
    };
    if overwrite == Overwrite::Create || placed.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    placed.map(|()| path)
}

/// The user preset at `path`; None for any other file.
#[must_use]
pub fn read(path: &Path) -> Option<UserPreset> {
    let meta = std::fs::metadata(path)
        .ok()
        .filter(|m| ours(path) && m.is_file() && m.len() <= LIMIT)?;
    let _ = meta;
    let preset: UserPreset = crate::load_json(path)?;
    (preset.version == VERSION && !ours(&preset.base)).then_some(preset)
}

fn inside(folder: &Path, path: &Path) -> io::Result<PathBuf> {
    let (folder, path) = (folder.canonicalize()?, path.canonicalize()?);
    if path.starts_with(&folder) && ours(&path) {
        Ok(path)
    } else {
        Err(invalid("not a KONTRA user preset"))
    }
}

/// Renames the preset at `path` to `name` in its folder; returns its new path.
///
/// # Errors
/// When `path` is not a user preset in `folder`, the name is invalid/taken, or rename fails.
pub fn rename(folder: &Path, path: &Path, name: &str) -> io::Result<PathBuf> {
    let real = inside(folder, path)?;
    let name = plain(name)?;
    let file = format!("{name}.{EXTENSION}");
    let to = real.with_file_name(&file);
    if to.exists() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, name));
    }
    std::fs::rename(&real, &to)?;
    let spelled = path.parent().filter(|dir| {
        dir.canonicalize().ok().as_deref() == to.parent() && path.file_name() == real.file_name()
    });
    Ok(spelled.map_or(to, |dir| dir.join(file)))
}

/// Deletes the preset at `path`.
///
/// # Errors
/// When `path` is not a user preset in `folder`, or it cannot be removed.
pub fn delete(folder: &Path, path: &Path) -> io::Result<()> {
    std::fs::remove_file(inside(folder, path)?)
}

fn dir_paths(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect()
}

/// `library`'s user presets, sorted by name.
#[must_use]
pub fn list(folder: &Path, library: &str) -> Vec<PathBuf> {
    let Ok(dir) = library_dir(folder, library) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = dir_paths(&dir).into_iter().filter(|p| ours(p)).collect();
    out.sort();
    out
}

/// Kontakt's `User Content` snapshot folder.
#[must_use]
pub fn kontakt_folder() -> Option<PathBuf> {
    Some(dirs::document_dir()?.join("Native Instruments/User Content"))
}

/// Kontakt user snapshots (`<folder>/<instrument>/*.nksn`) for `instruments`, sorted.
#[must_use]
pub fn snapshots<'a>(
    folder: &Path,
    instruments: impl IntoIterator<Item = &'a Path>,
) -> Vec<PathBuf> {
    let named = dir_paths(folder);
    let mut out = Vec::new();
    for stem in instruments.into_iter().filter_map(Path::file_stem) {
        let mut found: Vec<PathBuf> = named
            .iter()
            .filter(|d| d.file_name().is_some_and(|n| n.eq_ignore_ascii_case(stem)))
            .flat_map(|d| dir_paths(d))
            .filter(|p| {
                p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("nksn"))
            })
            .collect();
        found.sort();
        out.extend(found);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of this test alone, removed when dropped (also when an
    /// assertion fails).
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn kontakts_user_snapshots_list_by_instrument_name() {
        let root =
            Scratch(std::env::temp_dir().join(format!("kontra-snapshots-{}", std::process::id())));
        for file in [
            "strings/b.nksn",
            "Strings/a.NKSN",
            "Strings/notes.txt",
            "Piano/p.nksn",
        ] {
            let path = root.0.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        let listed = snapshots(&root.0, [Path::new("/lib/Instruments/Strings.nki")]);
        let mut names: Vec<_> = listed.iter().filter_map(|p| p.file_name()).collect();
        names.sort();
        assert_eq!(names, ["a.NKSN", "b.nksn"]);
        assert!(snapshots(&root.0.join("none"), [Path::new("Strings.nki")]).is_empty());
    }

    fn preset(scripts: Vec<Vec<String>>) -> UserPreset {
        UserPreset {
            version: VERSION,
            base: PathBuf::from("/lib/Piano.nki"),
            scripts,
            slot_types: Vec::new(),
            slot_responses: Vec::new(),
            mixer: Vec::new(),
            load_overrides: BTreeMap::new(),
        }
    }

    #[test]
    fn a_preset_saves_renames_and_deletes_only_inside_its_folder() {
        let root =
            Scratch(std::env::temp_dir().join(format!("kontra-presets-{}", std::process::id())));
        let folder = root.0.join("presets");
        let scripts = vec![vec!["1".to_owned()]];
        let one = preset(scripts.clone());
        let create = Overwrite::Create;
        // Only a plain file name is written: the caller cleans what was typed.
        for odd in ["../My Soft", "My: Soft*", ".hidden", " ", ""] {
            assert!(
                save(&folder, "Una/Corda", odd, &one, create).is_err(),
                "{odd}"
            );
        }
        let path = save(&folder, "Una/Corda", "My Soft", &one, create).unwrap();
        assert_eq!(path, folder.join("Una%2FCorda").join("My Soft.kontra"));
        assert_eq!(read(&path).map(|p| p.scripts), Some(scripts.clone()));
        assert_eq!(list(&folder, "Una/Corda"), std::slice::from_ref(&path));
        // Libraries whose names differ by a reserved character list apart.
        let other = save(&folder, "UnaCorda", "Bright", &one, create).unwrap();
        assert_eq!(list(&folder, "UnaCorda"), std::slice::from_ref(&other));
        // Creating over a preset of that name is refused; it stays as it was.
        let two = preset(vec![vec!["2".to_owned()]]);
        let taken = save(&folder, "Una/Corda", "My Soft", &two, create);
        assert_eq!(
            taken.map_err(|e| e.kind()),
            Err(io::ErrorKind::AlreadyExists)
        );
        assert_eq!(read(&path).map(|p| p.scripts), Some(scripts.clone()));
        // A preset too large to read back is refused before the file moves.
        let huge = preset(vec![vec!["x".repeat(usize::try_from(LIMIT).unwrap())]]);
        assert!(save(&folder, "Una/Corda", "My Soft", &huge, Overwrite::Replace).is_err());
        assert_eq!(read(&path).map(|p| p.scripts), Some(scripts.clone()));
        let replaced = save(&folder, "Una/Corda", "My Soft", &two, Overwrite::Replace).unwrap();
        assert_eq!(
            read(&replaced).map(|p| p.scripts),
            Some(two.scripts.clone())
        );
        // No temporary file stays behind.
        let files = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(files, 1);
        // The name is taken: no rename over it.
        let bright = save(&folder, "Una/Corda", "Bright", &one, create).unwrap();
        assert!(rename(&folder, &path, "Bright").is_err());
        let path = rename(&folder, &path, "Soft").unwrap();
        // The new path keeps the spelling of the folder it was listed under.
        assert_eq!(path, folder.join("Una%2FCorda").join("Soft.kontra"));
        // Nothing outside the folder, nor any other file, is removed.
        let outside = root.0.join("x.kontra");
        std::fs::write(&outside, b"{}").unwrap();
        assert!(delete(&folder, &outside).is_err());
        assert!(delete(&folder, &path).is_ok() && delete(&folder, &bright).is_ok());
        assert!(list(&folder, "Una/Corda").is_empty() && outside.exists());
        assert!(ours(Path::new("a.KONTRA")) && !ours(Path::new("a.nki")));
    }

    /// Without hard links the file is created in place, and a name that is
    /// taken is still refused.
    #[test]
    fn a_new_preset_is_created_where_files_cannot_be_linked() {
        let root =
            Scratch(std::env::temp_dir().join(format!("kontra-nolink-{}", std::process::id())));
        std::fs::create_dir_all(&root.0).unwrap();
        let (temp, path) = (root.0.join("t.tmp"), root.0.join("New.kontra"));
        std::fs::write(&temp, b"new").unwrap();
        let unlinkable = |_: &Path, _: &Path| Err(io::Error::from(io::ErrorKind::Unsupported));
        created(&temp, &path, b"new", unlinkable).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        let taken = created(&temp, &path, b"other", unlinkable);
        assert_eq!(
            taken.map_err(|e| e.kind()),
            Err(io::ErrorKind::AlreadyExists)
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
    }
}
