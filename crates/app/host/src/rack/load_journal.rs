//! Names the instrument a dead process was loading.
//!
//! A native crash, abort or forced quit leaves no Rust error behind. Each load
//! therefore holds one small locked file while it runs. The OS drops the lock
//! with the process, so a file whose lock is free belongs to a load that never
//! ended. Records stay on this machine, and go once the same path loads
//! without taking the process down.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// Interrupted loads kept on disk; older ones are deleted.
const KEPT: usize = 8;
const PREFIX: &str = "loading-";
const SUFFIX: &str = ".json";
/// An unreadable record this old is debris. A younger one may belong to a
/// process between creating its record and locking it.
const DEBRIS_AGE: u64 = 3_600;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(crate) struct LoadJournal {
    dir: PathBuf,
    /// Record file and the instrument it names.
    interrupted: Mutex<Vec<(PathBuf, String)>>,
}

/// One running load. The open file holds the lock.
pub(super) struct Running {
    file: File,
    at: PathBuf,
    path: String,
}

impl LoadJournal {
    /// Opens the journal in `dir`, with one notice per interrupted load.
    pub(super) fn open(dir: PathBuf) -> (Self, Vec<String>) {
        let now = unix_now();
        let mut found: Vec<(u64, PathBuf, String)> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let at = e.path();
                let started = started(e.file_name().to_str()?)?;
                match interrupted(&at)? {
                    Some(path) => return Some((started, at, path)),
                    None if now.saturating_sub(started) > DEBRIS_AGE => {
                        let _ = std::fs::remove_file(&at);
                    }
                    None => {}
                }
                None
            })
            .collect();
        found.sort_by_key(|f| std::cmp::Reverse(f.0));
        for (_, at, _) in found.drain(KEPT.min(found.len())..) {
            let _ = std::fs::remove_file(at);
        }
        let notices = found
            .iter()
            .map(|(started, _, path)| {
                format!(
                    "{path}: KONTRA stopped while loading this {} (crash or forced quit)",
                    age(now.saturating_sub(*started))
                )
            })
            .collect();
        let interrupted = found.into_iter().map(|(_, at, path)| (at, path)).collect();
        (
            Self {
                dir,
                interrupted: Mutex::new(interrupted),
            },
            notices,
        )
    }

    /// Records that `path` starts loading. A disk that refuses costs the
    /// record, never the load.
    pub(super) fn begin(&self, path: &Path) -> Option<Running> {
        std::fs::create_dir_all(&self.dir).ok()?;
        let at = self.dir.join(format!(
            "{PREFIX}{}-{}-{}{SUFFIX}",
            unix_now(),
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&at)
            .ok()?;
        let path = path.display().to_string();
        let mut running = Running { file, at, path };
        let body = serde_json::json!({"path": running.path}).to_string();
        // Lock first: a reader takes an unlocked record for an interrupted load.
        let written =
            running.file.try_lock().is_ok() && running.file.write_all(body.as_bytes()).is_ok();
        if !written {
            let _ = std::fs::remove_file(&running.at);
            return None;
        }
        Some(running)
    }

    /// The process outlived this load, whether it succeeded or failed.
    pub(super) fn end(&self, running: Running) {
        let Running { file, at, path } = running;
        let _ = std::fs::remove_file(at);
        drop(file);
        self.interrupted
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(at, old)| {
                let settled = *old == path;
                if settled {
                    let _ = std::fs::remove_file(at);
                }
                !settled
            });
    }
}

/// When the load named by record file `name` started. `None` for any file this
/// journal did not name.
fn started(name: &str) -> Option<u64> {
    let mut numbers = name.strip_prefix(PREFIX)?.strip_suffix(SUFFIX)?.split('-');
    let started = numbers.next()?.parse().ok()?;
    let rest: Vec<&str> = numbers.collect();
    (rest.len() == 2 && rest.iter().all(|n| n.parse::<u64>().is_ok())).then_some(started)
}

/// What a load that never ended read: `None` for one that still runs,
/// `Some(None)` for a record cut short.
fn interrupted(at: &Path) -> Option<Option<String>> {
    let mut file = File::open(at).ok()?;
    file.try_lock().ok()?;
    let mut body = String::new();
    let read = file.read_to_string(&mut body).is_ok();
    Some(
        read.then(|| serde_json::from_str::<serde_json::Value>(&body).ok())
            .flatten()
            .and_then(|record| Some(record.get("path")?.as_str()?.to_owned())),
    )
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn age(seconds: u64) -> String {
    let (n, unit) = match seconds {
        0..86_400 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    match n {
        0 => "less than an hour ago".into(),
        1 => format!("1 {unit} ago"),
        _ => format!("{n} {unit}s ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHILD_DIR: &str = "KONTRA_TEST_JOURNAL_DIR";
    const NAME: &str =
        "rack::load_journal::tests::a_load_that_kills_the_process_is_named_until_it_loads";

    /// The child really dies inside a load, as a native crash does.
    #[test]
    fn a_load_that_kills_the_process_is_named_until_it_loads() {
        let fatal = Path::new("/library/injected-abort.sfz");
        if let Some(dir) = std::env::var_os(CHILD_DIR) {
            let mut rack = crate::rack::tests::rack();
            rack.journal_loads(dir.into());
            let _ = rack.load(0, fatal);
            return; // A normal return makes the parent fail its child-status check.
        }
        let dir = std::env::temp_dir().join(format!("kontra-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME])
            .env(CHILD_DIR, &dir)
            .output()
            .unwrap();
        assert!(!child.status.success());

        let (journal, notices) = LoadJournal::open(dir.clone());
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(
            notices[0].starts_with("/library/injected-abort.sfz: KONTRA stopped while loading")
        );

        // A load still running is nobody's crash.
        let other = journal.begin(Path::new("/library/other.sfz")).unwrap();
        let (_, seen) = LoadJournal::open(dir.clone());
        assert_eq!(seen, notices);
        journal.end(other);

        let again = journal.begin(fatal).unwrap();
        journal.end(again);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_records_are_bounded_and_only_its_own_debris_is_removed() {
        let dir = std::env::temp_dir().join(format!("kontra-journal-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let now = unix_now();
        for n in 0..KEPT as u64 + 3 {
            let name = format!("{PREFIX}{}-1-{n}{SUFFIX}", now - n);
            std::fs::write(dir.join(name), format!(r#"{{"path":"/lib/{n}.sfz"}}"#)).unwrap();
        }
        let fresh = format!("{PREFIX}{now}-2-0{SUFFIX}");
        let stale = format!("{PREFIX}{}-2-1{SUFFIX}", now - DEBRIS_AGE - 1);
        let foreign = format!("{PREFIX}notes{SUFFIX}");
        for name in [&fresh, &stale, &foreign] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let (_, notices) = LoadJournal::open(dir.clone());
        assert_eq!(notices.len(), KEPT);
        assert!(
            notices[0].starts_with("/lib/0.sfz"),
            "newest first: {notices:?}"
        );
        assert!(dir.join(fresh).exists() && dir.join(foreign).exists());
        assert!(!dir.join(stale).exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), KEPT + 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
