//! An SDX sound library folder: `Name`, its configs (loose files in SD2-era
//! libraries, the `Configs` archive in SD3 ones) and `Sounds/` (banks and
//! `soundstats`).

use std::io;
use std::path::{Path, PathBuf};

use crate::config::{self, LibraryName, Unknowns};
use crate::text::{self, Node, TextError};
use crate::ttfs;

/// Whether `dir` is a library: a `Name` file and at least one `Sounds/*.obw`.
#[must_use]
pub fn is_library(dir: &Path) -> bool {
    dir.join("Name").is_file() && !banks(dir).is_empty()
}

/// The library's banks, sorted by number (`soundb2` before `soundb10`).
#[must_use]
pub fn banks(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<(u32, PathBuf)> = std::fs::read_dir(dir.join("Sounds"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| {
            let stem = p.file_stem()?.to_str()?;
            let ext = p.extension()?.to_str()?;
            let n = stem.strip_prefix("soundb")?.parse().ok()?;
            ext.eq_ignore_ascii_case("obw").then_some((n, p))
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, p)| p).collect()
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
}
