//! A protected bank's content key, searched for once (about 2 s of CPU) and
//! kept: in memory for this process, and in a private file under the user's
//! cache dir for the next one. Both are keyed by the bank's path, size and
//! modification time; a changed bank, or a cache file that can't be read,
//! searches again. A key is never written to a log or an error.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use anyhow::Result;
use uvi_file::access::recover_content_key;
use uvi_file::ufs::{Directory, Ufs};

/// A bank file's size and modification time in nanoseconds.
pub(crate) type Stamp = (u64, u128);

/// Tags the file layout; another first word is a miss.
const FORMAT: &str = "kontra-uvi-key-1";

type Keys = Mutex<HashMap<(PathBuf, Stamp), u64>>;
static KEYS: OnceLock<Keys> = OnceLock::new();

/// Normalizes a bank path for key-cache lookup so Windows verbatim (`\\?\`)
/// prefixes and separator/case differences resolve to the same cache entry.
pub(crate) fn normalize_key_path(path: &Path) -> PathBuf {
    let Some(s) = path.to_str() else {
        return path.to_path_buf();
    };
    let stripped = if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        s.to_owned()
    };
    #[cfg(windows)]
    let stripped = stripped.replace('/', "\\").to_ascii_lowercase();
    PathBuf::from(stripped)
}

pub(crate) fn file_id(path: &Path) -> Result<(PathBuf, Stamp)> {
    let meta = std::fs::metadata(path)?;
    let time = meta.modified()?.duration_since(std::time::UNIX_EPOCH)?;
    Ok((normalize_key_path(path), (meta.len(), time.as_nanos())))
}

/// Fast read-only check for whether a verified content key is already cached
/// for `path` (in memory or on disk). Never performs key recovery.
pub(crate) fn has_cached_key(path: &Path) -> bool {
    let Ok(id) = file_id(path) else {
        return false;
    };
    let keys = KEYS.get_or_init(Keys::default);
    if keys.lock().ok().is_some_and(|k| k.contains_key(&id)) {
        return true;
    }
    dirs::cache_dir()
        .map(|d| d.join("kontra").join("uvi-keys"))
        .and_then(|d| {
            load(&d, &id.0, id.1).or_else(|| {
                (id.0.as_path() != path)
                    .then(|| load(&d, path, id.1))
                    .flatten()
            })
        })
        .is_some()
}

pub(crate) fn content_key(
    path: &Path,
    ufs: &Ufs,
    directory: &Directory,
    id: (PathBuf, Stamp),
) -> Result<u64> {
    let keys = KEYS.get_or_init(Keys::default);
    if let Some(&key) = keys.lock().ok().as_ref().and_then(|k| k.get(&id)) {
        return Ok(key);
    }
    let dir = dirs::cache_dir().map(|d| d.join("kontra").join("uvi-keys"));
    let key = match dir.as_deref().and_then(|d| {
        load(d, &id.0, id.1).or_else(|| {
            (id.0.as_path() != path)
                .then(|| load(d, path, id.1))
                .flatten()
        })
    }) {
        Some(key) => key,
        None => {
            let key = recover_content_key(path, ufs, directory)?;
            if let Some(d) = &dir {
                // A cache that can't be written costs the next load a search.
                let _ = save(d, &id.0, id.1, key);
            }
            key
        }
    };
    if let Ok(mut k) = keys.lock() {
        k.insert(id, key);
    }
    Ok(key)
}

/// The cache file for the bank at `path`.
fn file(dir: &Path, path: &Path) -> PathBuf {
    let mut h = DefaultHasher::new();
    path.hash(&mut h);
    dir.join(format!("{:016x}", h.finish()))
}

/// The key saved for this bank at this stamp.
pub(crate) fn load(dir: &Path, path: &Path, stamp: Stamp) -> Option<u64> {
    let norm = normalize_key_path(path);
    load_exact(dir, &norm, stamp).or_else(|| {
        (norm.as_path() != path)
            .then(|| load_exact(dir, path, stamp))
            .flatten()
    })
}

fn load_exact(dir: &Path, path: &Path, stamp: Stamp) -> Option<u64> {
    let text = std::fs::read_to_string(file(dir, path)).ok()?;
    let mut f = text.trim_end_matches(['\r', '\n']).splitn(5, '\t');
    let (format, len, time, key) = (f.next()?, f.next()?, f.next()?, f.next()?);
    let saved = (len.parse().ok()?, time.parse().ok()?);
    (format == FORMAT && saved == stamp && f.next()? == path.to_str()?)
        .then(|| u64::from_str_radix(key, 16).ok())?
}

fn replace_file(tmp: &Path, target: &Path) -> std::io::Result<()> {
    match std::fs::rename(tmp, target) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(first_err) => {
            for _ in 0..3 {
                std::thread::sleep(std::time::Duration::from_millis(15));
                if std::fs::rename(tmp, target).is_ok() {
                    return Ok(());
                }
            }
            if !target.exists() {
                return Err(first_err);
            }
            let bak = target.with_extension(format!("bak.{}", std::process::id()));
            let _ = std::fs::remove_file(&bak);
            std::fs::rename(target, &bak)?;
            match std::fs::rename(tmp, target) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&bak);
                    Ok(())
                }
                Err(err) => {
                    let _ = std::fs::rename(&bak, target);
                    Err(err)
                }
            }
        }
        #[cfg(not(windows))]
        Err(err) => Err(err),
    }
}

/// Saves `key` readable by this user alone, through a unique temporary file
/// renamed into place.
pub(crate) fn save(dir: &Path, path: &Path, stamp: Stamp, key: u64) -> std::io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let norm = normalize_key_path(path);
    let Some(name) = norm.to_str() else {
        return Ok(());
    };
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        open.mode(0o600);
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(dir)?;
    let target = file(dir, &norm);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = target.with_extension(format!("tmp.{}.{seq}", std::process::id()));
    let written = open
        .open(&tmp)
        .and_then(|mut f| writeln!(f, "{FORMAT}\t{}\t{}\t{key:016x}\t{name}", stamp.0, stamp.1));
    let done = written.and_then(|()| replace_file(&tmp, &target));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_key_returns_only_for_the_same_bank_and_stamp() {
        let dir = std::env::temp_dir().join(format!("kontra-uvi-keys-{}", std::process::id()));
        let bank = Path::new("/libs/Winds.ufs");
        let stamp = (1_000, 42);
        assert_eq!(load(&dir, bank, stamp), None);
        save(&dir, bank, stamp, 0xDEAD_BEEF_0123).unwrap();
        assert_eq!(load(&dir, bank, stamp), Some(0xDEAD_BEEF_0123));
        assert_eq!(load(&dir, bank, (1_000, 43)), None, "bank changed");
        assert_eq!(load(&dir, Path::new("/libs/Other.ufs"), stamp), None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(file(&dir, bank))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::write(file(&dir, bank), "garbage").unwrap();
        assert_eq!(load(&dir, bank, stamp), None, "unreadable");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keys_normalize_windows_verbatim_paths_and_overwrite_cleanly() {
        let dir = std::env::temp_dir().join(format!("kontra-uvi-keys-win-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let normal = Path::new(r"C:\Users\Public\Documents\UVISoundBanks\Bank.ufs");
        let verbatim = Path::new(r"\\?\C:\Users\Public\Documents\UVISoundBanks\Bank.ufs");
        let unc = Path::new(r"\\server\share\Bank.ufs");
        let verbatim_unc = Path::new(r"\\?\UNC\server\share\Bank.ufs");

        assert_eq!(normalize_key_path(verbatim), normalize_key_path(normal));
        assert_eq!(normalize_key_path(verbatim_unc), normalize_key_path(unc));

        save(&dir, verbatim, (500, 10), 0x1111_2222_3333_4444).unwrap();
        assert_eq!(load(&dir, normal, (500, 10)), Some(0x1111_2222_3333_4444));
        // Overwriting an existing key cache entry succeeds without leaving temp files.
        save(&dir, normal, (600, 20), 0xAAAA_BBBB_CCCC_DDDD).unwrap();
        assert_eq!(load(&dir, verbatim, (600, 20)), Some(0xAAAA_BBBB_CCCC_DDDD));
        assert_eq!(load(&dir, normal, (500, 10)), None);
        // CRLF line endings (Windows) still parse cleanly.
        let target = file(&dir, &normalize_key_path(normal));
        let text = std::fs::read_to_string(&target).unwrap();
        std::fs::write(&target, format!("{}\r\n", text.trim_end())).unwrap();
        assert_eq!(load(&dir, normal, (600, 20)), Some(0xAAAA_BBBB_CCCC_DDDD));
        let count = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(count, 1, "no stale .tmp files left behind");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
