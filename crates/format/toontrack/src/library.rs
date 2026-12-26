//! An SDX sound library folder: `Name`, its configs (loose files in SD2-era
//! libraries, the `Configs` archive in SD3 ones) and `Sounds/` (banks and
//! `soundstats` / `soundstats.dat`, loose or inside a `StackPack*` `ttfs`
//! archive).

use std::collections::HashSet;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use kontra_format::io::ReadAt;

use crate::config::{self, LibraryName, Unknowns};
use crate::text::{self, Node, TextError};
use crate::ttfs;

/// One `.obw` sound bank, either a loose file under `Sounds/` or a member
/// inside a `StackPack*` `ttfs` archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BankSource {
    /// On-disk file to open (the `.obw` itself, or the `StackPack*` archive).
    pub path: PathBuf,
    /// Byte offset where the bank's `RIFF ttbw` starts (`0` for loose files).
    pub offset: u64,
    /// Byte length of the bank (`None` for a loose `.obw` file).
    pub size: Option<u64>,
    /// Bank file name (`soundb0.obw`).
    pub name: String,
}

/// Whether `dir` is Toontrack's empty `"Dummy ERROR"` sentinel (`SL-Dummy`).
#[must_use]
pub fn is_dummy_library(dir: &Path) -> bool {
    if dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("SL-Dummy"))
    {
        return true;
    }
    let Ok(bytes) = std::fs::read(dir.join("Name")) else {
        return false;
    };
    let Ok(nodes) = text::parse_bytes(&bytes) else {
        return false;
    };
    config::library_name(&nodes).is_some_and(|parsed| {
        parsed.id.eq_ignore_ascii_case("SL-Dummy")
            || parsed.title.eq_ignore_ascii_case("Dummy ERROR")
    })
}

/// Whether `dir` is a library: a `Name` file and at least one sound bank
/// (loose `Sounds/soundb*.obw` or inside a `StackPack*` `ttfs` archive),
/// excluding Toontrack's empty `"Dummy ERROR"` (`SL-Dummy`) sentinel.
#[must_use]
pub fn is_library(dir: &Path) -> bool {
    !is_dummy_library(dir) && dir.join("Name").is_file() && !bank_sources(dir).is_empty()
}

/// The library's loose banks, sorted by number (`soundb2` before `soundb10`).
#[must_use]
pub fn banks(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<(u32, PathBuf)> = std::fs::read_dir(dir.join("Sounds"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| {
            let n = bank_number(p.file_name()?.to_str()?)?;
            Some((n, p))
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, p)| p).collect()
}

/// `StackPack*` `ttfs` archive files in `dir` or `dir/Sounds`, sorted by path.
#[must_use]
pub fn stack_packs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = [dir.to_path_buf(), dir.join("Sounds")]
        .into_iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().starts_with("stackpack"))
        })
        .collect();
    out.sort();
    out
}

/// Every `.obw` bank of the library: loose `Sounds/soundb*.obw` first, then
/// any additional `soundb*.obw` members packed in `StackPack*` `ttfs`
/// archives (deduplicated by bank filename so loose banks take precedence).
#[must_use]
pub fn bank_sources(dir: &Path) -> Vec<BankSource> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<(u32, BankSource)> = Vec::new();
    for p in banks(dir) {
        if let Some(name) = p.file_name().and_then(|n| n.to_str()).map(str::to_owned)
            && let Some(n) = bank_number(&name)
        {
            seen.insert(name.to_ascii_lowercase());
            out.push((
                n,
                BankSource {
                    path: p,
                    offset: 0,
                    size: None,
                    name,
                },
            ));
        }
    }
    for pack in stack_packs(dir) {
        let Ok(file) = File::open(&pack) else {
            continue;
        };
        let Ok(len) = file.metadata().map(|m| m.len()) else {
            continue;
        };
        let Ok(members) = ttfs::index(&file, len) else {
            continue;
        };
        for m in members {
            let name = m.path.rsplit('/').next().unwrap_or(&m.path);
            let Some(n) = bank_number(name) else {
                continue;
            };
            if seen.insert(name.to_ascii_lowercase()) {
                out.push((
                    n,
                    BankSource {
                        path: pack.clone(),
                        offset: m.offset,
                        size: Some(m.size),
                        name: name.to_owned(),
                    },
                ));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    out.into_iter().map(|(_, s)| s).collect()
}

/// Reads the library's `soundstats` or `soundstats.dat` file, checking loose
/// `Sounds/soundstats`, `Sounds/soundstats.dat`, and then `StackPack*`
/// `ttfs` archives.
///
/// # Errors
/// `io::ErrorKind::NotFound` if no soundstats file exists, or any I/O error.
pub fn read_soundstats(dir: &Path) -> io::Result<(PathBuf, Vec<u8>)> {
    for rel in ["Sounds/soundstats", "Sounds/soundstats.dat"] {
        let p = dir.join(rel);
        if p.is_file() {
            return Ok((p.clone(), std::fs::read(&p)?));
        }
    }
    for pack in stack_packs(dir) {
        let Ok(file) = File::open(&pack) else {
            continue;
        };
        let Ok(len) = file.metadata().map(|m| m.len()) else {
            continue;
        };
        let Ok(members) = ttfs::index(&file, len) else {
            continue;
        };
        for m in members {
            let name = m.path.rsplit('/').next().unwrap_or(&m.path);
            if name.eq_ignore_ascii_case("soundstats")
                || name.eq_ignore_ascii_case("soundstats.dat")
            {
                let size = usize::try_from(m.size)
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "soundstats size"))?;
                let mut buf = vec![0u8; size];
                file.read_exact_at(m.offset, &mut buf)?;
                return Ok((pack, buf));
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("soundstats not found in {}", dir.display()),
    ))
}

/// Modification time and size of the library's soundstats source (for cache
/// invalidation).
#[must_use]
pub fn soundstats_meta(dir: &Path) -> Option<(Option<SystemTime>, u64)> {
    for rel in ["Sounds/soundstats", "Sounds/soundstats.dat"] {
        if let Ok(m) = std::fs::metadata(dir.join(rel)) {
            return Some((m.modified().ok(), m.len()));
        }
    }
    for pack in stack_packs(dir) {
        if let Ok(m) = std::fs::metadata(&pack) {
            return Some((m.modified().ok(), m.len()));
        }
    }
    None
}

fn bank_number(filename: &str) -> Option<u32> {
    let dot = filename.rfind('.')?;
    let stem = filename.get(..dot)?;
    let ext = filename.get(dot + 1..)?;
    if !ext.eq_ignore_ascii_case("obw") {
        return None;
    }
    let rest = stem
        .strip_prefix("soundb")
        .or_else(|| stem.strip_prefix("SOUNDB"))?;
    rest.parse().ok()
}

/// A library's text configs, by file name.
#[derive(Clone, Debug)]
pub struct Library {
    pub dir: PathBuf,
    pub name: LibraryName,
    files: Vec<(String, Vec<u8>)>,
}

/// Loose config files an SD2-era library keeps beside `Name`.
const LOOSE: &[&str] = &["uberconf", "micconf", "kitconf", "instrumentgroups"];

impl Library {
    /// Reads `dir`'s `Name` and configs.
    ///
    /// # Errors
    /// I/O errors, a `Name` that names no id, or a broken `Configs` archive.
    pub fn open(dir: &Path) -> io::Result<Self> {
        let name_nodes = text::parse_bytes(&std::fs::read(dir.join("Name"))?).map_err(bad)?;
        let name = config::library_name(&name_nodes)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Name names no library"))?;
        let mut files = Vec::new();
        let archive = dir.join("Configs");
        if archive.is_file() {
            files = ttfs::read(&std::fs::read(archive)?)?;
        } else {
            for f in LOOSE {
                if let Ok(bytes) = std::fs::read(dir.join(f)) {
                    files.push(((*f).to_owned(), bytes));
                }
            }
        }
        let mut lib = Self {
            dir: dir.to_path_buf(),
            name,
            files,
        };
        // Padconfs are named by `uberconf` (`SDX GM-padconf`).
        if let Ok(nodes) = lib.parse("uberconf") {
            let uber = config::uber(&nodes, &mut Unknowns::default());
            for (_, file) in uber.padconfigs {
                if lib.file(&file).is_none()
                    && let Ok(bytes) = std::fs::read(dir.join(&file))
                {
                    lib.files.push((file, bytes));
                }
            }
        }
        Ok(lib)
    }

    /// The config `name`'s bytes.
    #[must_use]
    pub fn file(&self, name: &str) -> Option<&[u8]> {
        self.files
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, b)| b.as_slice())
    }

    /// Every config, as (name, bytes).
    #[must_use]
    pub fn files(&self) -> &[(String, Vec<u8>)] {
        &self.files
    }

    /// Parses the config `name` (missing: empty).
    ///
    /// # Errors
    /// Its [`TextError`].
    pub fn parse(&self, name: &str) -> Result<Vec<Node>, TextError> {
        self.file(name).map_or(Ok(Vec::new()), text::parse_bytes)
    }
}

fn bad(e: TextError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a nested `ttfs` with one `Sounds` directory containing `files`.
    fn write_sounds_pack(files: &[(&str, &[u8])]) -> Vec<u8> {
        let root_entry = 8 + "Sounds".len() + 1;
        let sub_at = 20 + root_entry;
        let sub_table: usize = 4 + files.iter().map(|(n, _)| 8 + n.len() + 1).sum::<usize>();
        let mut offset = sub_at + sub_table;
        let mut out = b"ttfs".to_vec();
        out.extend([0; 12]);
        // Root table: 1 directory entry ("Sounds", size=0, offset=sub_at)
        out.extend(1u32.to_le_bytes());
        out.extend(u32::try_from(sub_at).unwrap().to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.extend(b"Sounds\0");
        // Subdirectory table
        out.extend(u32::try_from(files.len()).unwrap().to_le_bytes());
        for (name, body) in files {
            out.extend(u32::try_from(offset).unwrap().to_le_bytes());
            out.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
            out.extend(name.as_bytes());
            out.push(0);
            offset += body.len();
        }
        for (_, body) in files {
            out.extend(*body);
        }
        out
    }

    #[test]
    fn loose_and_archived_libraries_read_the_same_configs() {
        let root = std::env::temp_dir().join(format!("kontra-tt-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let uber = b"padconfigs {\nSDX GM-padconf\n}\n".as_slice();
        let pad = b"pad {\nname kickR\n}\n".as_slice();
        for (sub, archived) in [("loose", false), ("sd3", true)] {
            let dir = root.join(sub);
            std::fs::create_dir_all(dir.join("Sounds")).unwrap();
            std::fs::write(dir.join("Name"), b"\"Test Lib\" SL-TEST\n").unwrap();
            std::fs::write(dir.join("Sounds/soundb2.obw"), b"").unwrap();
            std::fs::write(dir.join("Sounds/soundb10.obw"), b"").unwrap();
            if archived {
                let members: [(&str, &[u8]); 2] = [("uberconf", uber), ("GM-padconf", pad)];
                std::fs::write(dir.join("Configs"), ttfs::write(&members)).unwrap();
            } else {
                std::fs::write(dir.join("uberconf"), uber).unwrap();
                std::fs::write(dir.join("GM-padconf"), pad).unwrap();
            }
            assert!(is_library(&dir));
            let names: Vec<_> = banks(&dir)
                .iter()
                .map(|p| p.file_name().unwrap().to_owned())
                .collect();
            assert_eq!(names, ["soundb2.obw", "soundb10.obw"]);
            let lib = Library::open(&dir).unwrap();
            assert_eq!(lib.name.id, "SL-TEST");
            assert_eq!(lib.file("GM-padconf"), Some(pad), "{sub}");
            assert_eq!(lib.file("uberconf"), Some(uber), "{sub}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn soundstats_dat_and_stackpack_only_library_are_discovered() {
        let root = std::env::temp_dir().join(format!("kontra-tt-sp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        // 1. Loose `Sounds/soundstats.dat` fallback.
        let dat_dir = root.join("dat");
        std::fs::create_dir_all(dat_dir.join("Sounds")).unwrap();
        std::fs::write(dat_dir.join("Name"), b"\"Dat Lib\" SL-DAT\n").unwrap();
        std::fs::write(dat_dir.join("Sounds/soundb0.obw"), b"RIFF").unwrap();
        let stats_bytes = b"\"Kick\" \"_intensity\"\n\"KD01_01_FK_FH_R_A\"\n1 0.5 100 0 0 0\n";
        std::fs::write(dat_dir.join("Sounds/soundstats.dat"), stats_bytes).unwrap();
        let (src, got) = read_soundstats(&dat_dir).unwrap();
        assert!(src.ends_with("soundstats.dat"));
        assert_eq!(got, stats_bytes);

        // 2. StackPack-only library (no loose `Sounds/` dir at all).
        let sp_dir = root.join("sp");
        std::fs::create_dir_all(&sp_dir).unwrap();
        std::fs::write(sp_dir.join("Name"), b"\"Pack Lib\" SL-PACK\n").unwrap();
        let pack = write_sounds_pack(&[
            ("soundb0.obw", b"RIFF\x04\x00\x00\x00ttbw"),
            ("soundstats.dat", stats_bytes),
        ]);
        std::fs::write(sp_dir.join("StackPack"), &pack).unwrap();
        assert!(is_library(&sp_dir));
        let sources = bank_sources(&sp_dir);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].name, "soundb0.obw");
        assert!(sources[0].offset > 0);
        assert_eq!(sources[0].size, Some(12));
        let (sp_stats_src, sp_stats_got) = read_soundstats(&sp_dir).unwrap();
        assert!(sp_stats_src.ends_with("StackPack"));
        assert_eq!(sp_stats_got, stats_bytes);

        // 3. EZX / SD3 `Sounds/StackPack*` layout (no loose `.obw` files).
        let ezx_dir = root.join("ezx");
        std::fs::create_dir_all(ezx_dir.join("Sounds")).unwrap();
        std::fs::write(ezx_dir.join("Name"), b"\"EZX Lib\" EZX_LIB\n").unwrap();
        std::fs::write(ezx_dir.join("Sounds/StackPack0"), &pack).unwrap();
        assert!(is_library(&ezx_dir));
        assert_eq!(bank_sources(&ezx_dir).len(), 1);
        let (ezx_src, ezx_got) = read_soundstats(&ezx_dir).unwrap();
        assert!(ezx_src.ends_with("StackPack0"));
        assert_eq!(ezx_got, stats_bytes);

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn dummy_sentinel_library_is_rejected_by_is_library() {
        let root = std::env::temp_dir().join(format!("kontra-tt-dummy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let by_dir = root.join("SL-Dummy");
        std::fs::create_dir_all(by_dir.join("Sounds")).unwrap();
        std::fs::write(by_dir.join("Name"), b"\"Dummy ERROR\" SL-Dummy\n").unwrap();
        std::fs::write(by_dir.join("Sounds/soundb0.obw"), b"RIFF").unwrap();
        assert!(is_dummy_library(&by_dir));
        assert!(!is_library(&by_dir));

        let by_name = root.join("RenamedDummy");
        std::fs::create_dir_all(by_name.join("Sounds")).unwrap();
        std::fs::write(by_name.join("Name"), b"\"Dummy ERROR\" SL-Dummy\n").unwrap();
        std::fs::write(by_name.join("Sounds/soundb0.obw"), b"RIFF").unwrap();
        assert!(is_dummy_library(&by_name));
        assert!(!is_library(&by_name));

        std::fs::remove_dir_all(&root).unwrap();
    }
}
