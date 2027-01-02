//! The library index: every library the player has, kept between sessions
//! as the catalog's source of truth.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Catalog, Library, Root};

const VERSION: u32 = 1;
const CHUNK: u64 = 64 * 1024;
const FNV: u64 = 0xcbf2_9ce4_8422_2325;

/// One scanned root and its modification timestamp at the time of the scan.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootStamp {
    pub path: PathBuf,
    pub stamp: Option<u128>,
}

/// Full contents of a saved library index: catalogued libraries plus optional
/// root mtime stamps recorded by the last completed scan.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IndexSnapshot {
    pub libraries: Vec<Library>,
    pub roots: Vec<RootStamp>,
}

#[derive(Default, Serialize, Deserialize)]
struct File {
    version: u32,
    libraries: Vec<Library>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    roots: Vec<RootStamp>,
}

#[derive(Clone, Debug)]
struct RootMatcher {
    single: bool,
    lex: PathBuf,
    canon: Option<PathBuf>,
}

impl RootMatcher {
    fn new(root: &Root) -> Self {
        let lex = crate::lexical_path(&root.path);
        let canon = crate::path_identity(&root.path);
        Self {
            single: root.single,
            canon: (canon != lex).then_some(canon),
            lex,
        }
    }

    fn matches_root(&self, p: &Path) -> bool {
        p == self.lex || self.canon.as_deref().is_some_and(|c| p == c)
    }

    fn matches_descendant(&self, p: &Path) -> bool {
        p.starts_with(&self.lex) || self.canon.as_deref().is_some_and(|c| p.starts_with(c))
    }

    fn matches_library(&self, p: &Path) -> bool {
        if self.single {
            self.matches_root(p)
        } else {
            self.matches_descendant(p)
        }
    }
}

pub(crate) fn root_contains_library(root: &Root, dir: &Path) -> bool {
    let p = crate::lexical_path(dir);
    RootMatcher::new(root).matches_library(&p)
}

/// Precomputed lexical and canonical root matchers for fast, zero-syscall
/// per-entry containment checks.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    roots: Vec<RootMatcher>,
}

impl Scope {
    #[must_use]
    pub fn new(roots: &[Root]) -> Self {
        Self {
            roots: roots.iter().map(RootMatcher::new).collect(),
        }
    }

    /// True when library directory `dir` belongs to any root in this scope.
    #[must_use]
    pub fn contains_library(&self, dir: &Path) -> bool {
        let p = crate::lexical_path(dir);
        self.roots.iter().any(|r| r.matches_library(&p))
    }

    /// True when file or folder `path` sits at or inside any root in this scope
    /// (regardless of `single`, for bank/metadata cache entries).
    #[must_use]
    pub fn contains_descendant(&self, path: &Path) -> bool {
        let p = crate::lexical_path(path);
        self.roots.iter().any(|r| r.matches_descendant(&p))
    }

    /// True when `path` equals one of this scope's roots.
    #[must_use]
    pub fn matches_root(&self, path: &Path) -> bool {
        let p = crate::lexical_path(path);
        self.roots.iter().any(|r| r.matches_root(&p))
    }
}

/// `path`'s modification time in nanoseconds (folding companion `<Bank>.ufs.patch`
/// size and mtime for `.ufs` banks so hotfix patches invalidate cached stamps).
#[must_use]
pub fn mtime(path: &Path) -> Option<u128> {
    crate::file_stamp(path).map(|(_, nanos)| nanos)
}

/// Every stamped folder still has the time it was stamped with.
pub(crate) fn unchanged(stamps: &[(PathBuf, u128)]) -> bool {
    stamps.iter().all(|(p, t)| mtime(p) == Some(*t))
}

fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A file's size and a hash of its first and last 64 KiB.
fn fingerprint(path: &Path) -> Option<(u64, u64)> {
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let mut buf = Vec::new();
    (&mut f).take(CHUNK).read_to_end(&mut buf).ok()?;
    if size > CHUNK {
        f.seek(SeekFrom::Start(size - CHUNK.min(size - CHUNK)))
            .ok()?;
        f.take(CHUNK).read_to_end(&mut buf).ok()?;
    }
    Some((size, fnv(FNV, &buf)))
}

fn relative(dir: &Path, p: &Path) -> PathBuf {
    p.strip_prefix(dir).unwrap_or(p).to_path_buf()
}

fn under(dir: &Path, rel: &Path) -> PathBuf {
    if rel.as_os_str().is_empty() {
        dir.to_path_buf()
    } else {
        dir.join(rel)
    }
}

/// Stable library identity across folder moves/renames.
#[must_use]
pub fn identity(dir: &Path, product: Option<&str>, presets: &[PathBuf]) -> String {
    if let Some(product) = product {
        return format!("nicnt:{product}");
    }
    if dir.is_file() {
        let (size, fp) = fingerprint(dir).unwrap_or_default();
        return format!("bank:{}:{size}:{fp:016x}", crate::ext(dir));
    }
    let names = presets.iter().fold(FNV, |h, p| {
        let rel = relative(dir, p).to_string_lossy().replace('\\', "/");
        fnv(fnv(h, rel.as_bytes()), &[0])
    });
    let (size, fp) = presets
        .iter()
        .find(|p| p.is_file())
        .and_then(|p| fingerprint(p))
        .unwrap_or_default();
    format!("dir:{names:016x}:{size}:{fp:016x}")
}

/// Decodes an index snapshot from raw JSON bytes, re-anchoring relative paths
/// to each library's folder. Returns `None` on invalid JSON or version mismatch.
#[must_use]
pub fn decode_snapshot(bytes: &[u8]) -> Option<IndexSnapshot> {
    let file = serde_json::from_slice::<File>(bytes)
        .ok()
        .filter(|f| f.version == VERSION)?;
    let libraries = file
        .libraries
        .into_iter()
        .map(|mut l| {
            let dir = l.dir.clone();
            for p in l.presets.iter_mut().chain(&mut l.art) {
                *p = under(&dir, p);
            }
            for (p, _) in &mut l.stamps {
                *p = under(&dir, p);
            }
            l
        })
        .collect();
    Some(IndexSnapshot {
        libraries,
        roots: file.roots,
    })
}

/// Loads the saved index snapshot at `path`, or `None` if missing/corrupt.
#[must_use]
pub fn load_snapshot(path: &Path) -> Option<IndexSnapshot> {
    let bytes = std::fs::read(path).ok()?;
    decode_snapshot(&bytes)
}

/// The libraries saved at `path`, with paths re-anchored to each library's folder.
#[must_use]
pub fn load(path: &Path) -> Vec<Library> {
    load_snapshot(path).map(|s| s.libraries).unwrap_or_default()
}

/// Atomically writes `libraries` and optional `roots` stamps to `path` with
/// library paths relative to each library's folder.
///
/// # Errors
/// When the file can't be written.
pub fn save_with_roots(
    path: &Path,
    libraries: &[Library],
    roots: &[RootStamp],
) -> std::io::Result<()> {
    let libraries = libraries
        .iter()
        .map(|l| {
            let rel = |v: &[PathBuf]| v.iter().map(|p| relative(&l.dir, p)).collect();
            Library {
                presets: rel(&l.presets),
                art: rel(&l.art),
                stamps: l
                    .stamps
                    .iter()
                    .map(|(p, t)| (relative(&l.dir, p), *t))
                    .collect(),
                ..l.clone()
            }
        })
        .collect();
    let bytes = serde_json::to_vec(&File {
        version: VERSION,
        libraries,
        roots: roots.to_vec(),
    })?;
    moose_core::file::write(path, bytes)
}

/// Atomically writes `libraries` to `path` with paths relative to each library's folder.
///
/// # Errors
/// When the file can't be written.
pub fn save(path: &Path, libraries: &[Library]) -> std::io::Result<()> {
    save_with_roots(path, libraries, &[])
}

/// Keeps only libraries in `libraries` that belong to `roots`.
pub fn retain_in_scope(libraries: &mut Vec<Library>, roots: &[Root]) {
    let scope = Scope::new(roots);
    libraries.retain(|l| scope.contains_library(&l.dir));
}

/// Returns clones of libraries in `libraries` that belong to `roots`.
#[must_use]
pub fn in_scope(libraries: &[Library], roots: &[Root]) -> Vec<Library> {
    let scope = Scope::new(roots);
    libraries
        .iter()
        .filter(|l| scope.contains_library(&l.dir))
        .cloned()
        .collect()
}

/// Keeps only root stamps that correspond to one of `roots`.
#[must_use]
pub fn roots_in_scope(stamps: &[RootStamp], roots: &[Root]) -> Vec<RootStamp> {
    let scope = Scope::new(roots);
    stamps
        .iter()
        .filter(|sr| scope.matches_root(&sr.path))
        .cloned()
        .collect()
}

/// Returns `true` when `snapshot` already covers every root in `roots` and
/// neither the recorded root timestamps nor any in-scope library in
/// `scoped_libraries` has become stale on disk.
#[must_use]
pub fn is_fresh_for_roots(
    roots: &[Root],
    snapshot: &IndexSnapshot,
    scoped_libraries: &[Library],
) -> bool {
    if roots.is_empty() {
        return true;
    }
    for root in roots {
        let matcher = RootMatcher::new(root);
        let saved = snapshot
            .roots
            .iter()
            .find(|sr| matcher.matches_root(&crate::lexical_path(&sr.path)));
        if let Some(saved) = saved {
            if mtime(&root.path) != saved.stamp {
                return false;
            }
        } else if root.path.exists() {
            let has_cached = scoped_libraries
                .iter()
                .any(|l| matcher.matches_library(&crate::lexical_path(&l.dir)));
            if !has_cached {
                return false;
            }
        }
    }
    let catalog = Catalog {
        libraries: scoped_libraries.to_vec(),
        issues: Vec::new(),
        roots: Vec::new(),
    };
    !stale(&catalog)
}

/// Folds scan results into the previous index, returning `(old, new)` moved folders.
pub fn reconcile(
    previous: &[Library],
    catalog: &mut Catalog,
    roots: &[Root],
) -> Vec<(PathBuf, PathBuf)> {
    let mut moved = Vec::new();
    let mut offline = Vec::new();
    for prev in previous {
        if let Some(now) = catalog.libraries.iter_mut().find(|l| l.dir == prev.dir) {
            if now.moved_from.is_empty() {
                now.moved_from.clone_from(&prev.moved_from);
            }
            continue;
        }
        let gone = !prev.dir.exists();
        if gone
            && !prev.id.is_empty()
            && let Some(now) = catalog
                .libraries
                .iter_mut()
                .find(|l| l.id == prev.id && !previous.iter().any(|p| p.dir == l.dir))
        {
            now.moved_from.clone_from(&prev.moved_from);
            now.moved_from.push(prev.dir.clone());
            moved.push((prev.dir.clone(), now.dir.clone()));
            continue;
        }
        let Some(root) = roots.iter().find(|r| r.contains_path(&prev.dir)) else {
            continue;
        };
        let unreadable = catalog
            .roots
            .iter()
            .find(|s| s.path == root.path)
            .and_then(|s| s.error.as_ref().map(|_| s.summary()));
        if !gone && unreadable.is_none() {
            continue;
        }
        offline.push(Library {
            offline: Some(unreadable.unwrap_or_else(|| "not found".into())),
            ..prev.clone()
        });
    }
    let mut all = std::mem::take(&mut catalog.libraries);
    all.extend(offline);
    catalog.libraries = crate::unique(all);
    moved
}

/// Whether anything a scan saw changed since (root mtime, offline comeback, or stamps).
#[must_use]
pub fn stale(catalog: &Catalog) -> bool {
    catalog.roots.iter().any(|r| mtime(&r.path) != r.stamp)
        || catalog.libraries.iter().any(|l| match &l.offline {
            Some(_) => l.dir.exists(),
            None => !l.stamps.is_empty() && !unchanged(&l.stamps),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cache, Progress};

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kontra-index-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn library(at: &Path) {
        std::fs::create_dir_all(at.join("Pads")).unwrap();
        std::fs::write(at.join("Lead.sfz"), b"<region> sample=a.wav").unwrap();
        std::fs::write(at.join("Pads/Warm.sfz"), b"<region> sample=b.wav").unwrap();
    }

    fn root(path: &Path) -> Vec<Root> {
        vec![Root {
            path: path.to_path_buf(),
            single: false,
            auto: false,
        }]
    }

    fn scan(roots: &[Root], previous: &[Library]) -> Catalog {
        let mut cache = Cache::default();
        let inspect = |_: &Path| {
            Ok(crate::BankListing {
                presets: vec!["000:000 Grand.sf2p".into()],
                protection: crate::ProtectionStatus::Open,
            })
        };
        let mut c =
            crate::scan_incremental(roots, &Progress::default(), &mut cache, &inspect, previous)
                .unwrap();
        reconcile(previous, &mut c, roots);
        c
    }

    #[test]
    fn index_round_trips_and_keeps_relative_presets() {
        let dir = tmp("round");
        library(&dir.join("libs/Synth"));
        let catalog = scan(&root(&dir.join("libs")), &[]);
        assert_eq!(catalog.libraries.len(), 1);
        let file = dir.join("index.json");
        save(&file, &catalog.libraries).unwrap();
        let json = std::fs::read_to_string(&file).unwrap();
        assert!(
            json.contains("\"Lead.sfz\""),
            "presets are relative: {json}"
        );
        assert_eq!(load(&file), catalog.libraries);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unreadable_library_stays_offline_not_dropped() {
        let dir = tmp("offline");
        let drive = dir.join("drive");
        library(&drive.join("Synth"));
        let roots = root(&drive);
        let before = scan(&roots, &[]);
        // The drive is unmounted: the root itself is gone.
        std::fs::rename(&drive, dir.join("away")).unwrap();
        let after = scan(&roots, &before.libraries);
        assert_eq!(after.libraries.len(), 1);
        let l = &after.libraries[0];
        assert_eq!(l.offline.as_deref(), Some("not found"));
        assert_eq!(
            l.presets, before.libraries[0].presets,
            "presets stay listed"
        );
        // Mounted again: stale, and the next scan brings it back online.
        std::fs::rename(dir.join("away"), &drive).unwrap();
        assert!(stale(&after));
        let back = scan(&roots, &after.libraries);
        assert_eq!(back.libraries[0].offline, None);
        // A root the player removed drops its libraries.
        assert!(scan(&[], &back.libraries).libraries.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unchanged_library_is_not_walked_again() {
        let dir = tmp("incremental");
        let lib = dir.join("libs/Synth");
        library(&lib);
        let roots = root(&dir.join("libs"));
        let mut known = scan(&roots, &[]).libraries;
        assert!(!stale(&scan(&roots, &[])));
        // A marker only a reuse keeps: the walk is skipped.
        let marker = lib.join("Pads/Marker.sfz");
        known[0].presets.push(marker.clone());
        let again = scan(&roots, &known);
        assert!(again.libraries[0].presets.contains(&marker));
        // A folder that changes is walked again.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(lib.join("Pads/Cold.sfz"), b"<region> sample=c.wav").unwrap();
        assert!(stale(&again));
        let walked = scan(&roots, &again.libraries);
        assert!(!walked.libraries[0].presets.contains(&marker));
        assert!(
            walked.libraries[0]
                .presets
                .contains(&lib.join("Pads/Cold.sfz"))
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn identity_survives_a_folder_rename() {
        let dir = tmp("identity");
        let libs = dir.join("libs");
        library(&libs.join("Synth v1.0"));
        std::fs::write(libs.join("Piano.sf2"), vec![7u8; 200_000]).unwrap();
        let first = scan(&root(&libs), &[]);
        std::fs::rename(libs.join("Synth v1.0"), libs.join("Synth (renamed)")).unwrap();
        std::fs::rename(libs.join("Piano.sf2"), libs.join("Grand.sf2")).unwrap();
        let second = scan(&root(&libs), &first.libraries);
        let ids = |c: &Catalog| {
            let mut v: Vec<String> = c.libraries.iter().map(|l| l.id.clone()).collect();
            v.sort();
            v
        };
        assert_eq!(ids(&first).len(), 2);
        assert_eq!(ids(&first), ids(&second));
        assert!(second.libraries.iter().all(|l| l.offline.is_none()));
        assert!(identity(Path::new("/x"), Some("Komplete|NI"), &[]).starts_with("nicnt:"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A rescan finds the libraries the index knows from their stamps,
    /// without listing their folders again; one that changed is listed.
    #[test]
    fn a_rescan_stats_known_libraries_instead_of_listing_them() {
        let dir = tmp("known");
        library(&dir.join("libs/Vendor/A"));
        library(&dir.join("libs/Vendor/B"));
        let roots = root(&dir.join("libs"));
        let before = scan(&roots, &[]);
        assert_eq!(before.libraries.len(), 2);
        let rescan = |previous: &[Library]| {
            let progress = Progress::default();
            let inspect = |_: &Path| Err(crate::BankError::failed("-"));
            let c = crate::scan_incremental(
                &roots,
                &progress,
                &mut Cache::default(),
                &inspect,
                previous,
            )
            .unwrap();
            (
                c,
                progress.folders.load(std::sync::atomic::Ordering::Relaxed),
            )
        };
        let (again, listed) = rescan(&before.libraries);
        assert_eq!(again.libraries, before.libraries);
        assert_eq!(listed, 2, "only the root and the vendor folder");
        std::fs::write(dir.join("libs/Vendor/B/Pads/New.sfz"), b"<region>").unwrap();
        let (changed, listed) = rescan(&again.libraries);
        assert!(listed > 2, "the changed library is listed again");
        let b = changed
            .libraries
            .iter()
            .find(|l| l.dir.ends_with("B"))
            .unwrap();
        assert!(b.presets.iter().any(|p| p.ends_with("Pads/New.sfz")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A paused scan waits at its next check; resuming or stopping it lets
    /// it go on.
    #[test]
    fn a_paused_scan_goes_on_when_resumed_or_stopped() {
        let progress = std::sync::Arc::new(Progress::default());
        progress.pause(true);
        let waiter = {
            let p = std::sync::Arc::clone(&progress);
            std::thread::spawn(move || p.canceled())
        };
        progress.pause(false);
        assert!(!waiter.join().unwrap(), "resumed, not canceled");
        progress.pause(true);
        let waiter = {
            let p = std::sync::Arc::clone(&progress);
            std::thread::spawn(move || p.canceled())
        };
        progress.stop();
        assert!(waiter.join().unwrap(), "a stop wakes a paused scan");
    }

    #[test]
    fn a_moved_library_is_relocated_by_identity() {
        let dir = tmp("relocate");
        let (old, new) = (dir.join("a/HDD/Synth"), dir.join("b/SSD/Vendor/Synth"));
        library(&old);
        let roots = [root(&dir.join("a")), root(&dir.join("b"))].concat();
        std::fs::create_dir_all(dir.join("b")).unwrap();
        let before = scan(&roots, &[]);
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::rename(&old, &new).unwrap();
        let mut c = crate::scan_incremental(
            &roots,
            &Progress::default(),
            &mut Cache::default(),
            &|_: &Path| Err(crate::BankError::failed("-")),
            &before.libraries,
        )
        .unwrap();
        let moved = reconcile(&before.libraries, &mut c, &roots);
        assert_eq!(moved, [(old.clone(), new.clone())]);
        assert_eq!(c.libraries.len(), 1, "relocated, not listed twice");
        assert_eq!(c.libraries[0].dir, new);
        assert_eq!(c.libraries[0].moved_from, [old]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn scope_filters_libraries_by_explicit_roots_and_single_semantics() {
        let dir = tmp("scope");
        let explicit = dir.join("explicit");
        let sibling = dir.join("explicit2");
        let single_lib = dir.join("single_lib");
        let outside = dir.join("outside");
        library(&explicit.join("Strings"));
        library(&sibling.join("Brass"));
        library(&single_lib);
        library(&single_lib.join("Nested"));
        library(&outside.join("Leak"));

        let roots = vec![
            Root {
                path: explicit.clone(),
                single: false,
                auto: false,
            },
            Root {
                path: single_lib.clone(),
                single: true,
                auto: false,
            },
        ];

        let all = vec![
            Library {
                dir: explicit.join("Strings"),
                name: "Strings".into(),
                ..Library::default()
            },
            Library {
                dir: explicit.join("OfflineLib"),
                name: "OfflineLib".into(),
                offline: Some("not found".into()),
                ..Library::default()
            },
            Library {
                dir: sibling.join("Brass"),
                name: "Brass".into(),
                ..Library::default()
            },
            Library {
                dir: single_lib.clone(),
                name: "Single".into(),
                ..Library::default()
            },
            Library {
                dir: single_lib.join("Nested"),
                name: "NestedUnderSingle".into(),
                ..Library::default()
            },
            Library {
                dir: outside.join("Leak"),
                name: "Leak".into(),
                ..Library::default()
            },
        ];

        let kept = in_scope(&all, &roots);
        let names: Vec<&str> = kept.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Strings", "OfflineLib", "Single"]);

        // Cache::retain_in_scope keeps entries inside both folder and single roots
        // and drops out-of-scope entries.
        let bank_in = explicit.join("Strings/In.sf2");
        let bank_single = single_lib.join("InsideSingle.sf2");
        let bank_out = outside.join("Leak/Out.sf2");
        std::fs::write(&bank_in, b"in").unwrap();
        std::fs::write(&bank_single, b"single").unwrap();
        std::fs::write(&bank_out, b"out").unwrap();

        let mut cache = Cache::default();
        let inspect = |_: &Path| {
            Ok(crate::BankListing {
                presets: vec!["000:000 Patch.sf2p".into()],
                protection: crate::ProtectionStatus::Open,
            })
        };
        let _ = cache.bank_listing(&bank_in, &inspect);
        let _ = cache.bank_listing(&bank_single, &inspect);
        let _ = cache.bank_listing(&bank_out, &inspect);
        assert_eq!(cache.len(), 3);
        let dropped = cache.retain_in_scope(&roots);
        assert_eq!(dropped, 1);
        assert_eq!(cache.len(), 2);

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn index_snapshot_round_trips_root_stamps_and_detects_warm_vs_stale() {
        let dir = tmp("snapshot-fresh");
        let explicit = dir.join("explicit");
        let empty = dir.join("empty");
        let other = dir.join("other");
        library(&explicit.join("Synth"));
        std::fs::create_dir_all(&empty).unwrap();
        library(&other.join("Unrelated"));

        let explicit_root = Root {
            path: explicit.clone(),
            single: false,
            auto: false,
        };
        let empty_root = Root {
            path: empty.clone(),
            single: false,
            auto: false,
        };

        let catalog = scan(
            &[
                explicit_root.clone(),
                empty_root.clone(),
                Root {
                    path: other.clone(),
                    single: false,
                    auto: false,
                },
            ],
            &[],
        );

        // 1. Legacy v1 file (no `roots` field) with in-scope + out-of-scope rows is warm
        //    for `explicit_root` when unchanged, even with unrelated rows in the raw file.
        let legacy_file = dir.join("legacy-index.json");
        save(&legacy_file, &catalog.libraries).unwrap();
        let legacy_snap = load_snapshot(&legacy_file).unwrap();
        assert!(legacy_snap.roots.is_empty());
        let scoped = in_scope(&legacy_snap.libraries, std::slice::from_ref(&explicit_root));
        assert_eq!(scoped.len(), 1);
        assert!(
            is_fresh_for_roots(std::slice::from_ref(&explicit_root), &legacy_snap, &scoped),
            "warm legacy index covering explicit root must not force a startup rescan"
        );
        // Uncovered existing empty root with no root stamp triggers initial scan.
        assert!(
            !is_fresh_for_roots(
                &[explicit_root.clone(), empty_root.clone()],
                &legacy_snap,
                &scoped,
            ),
            "uncovered existing root without a recorded root stamp must scan"
        );

        // 2. Snapshot saved with root stamps marks even an empty root warm until modified.
        let stamped_file = dir.join("stamped-index.json");
        let root_stamps = vec![
            RootStamp {
                path: explicit.clone(),
                stamp: mtime(&explicit),
            },
            RootStamp {
                path: empty.clone(),
                stamp: mtime(&empty),
            },
        ];
        save_with_roots(&stamped_file, &scoped, &root_stamps).unwrap();
        let stamped_snap = load_snapshot(&stamped_file).unwrap();
        assert_eq!(stamped_snap.roots, root_stamps);
        assert!(is_fresh_for_roots(
            &[explicit_root.clone(), empty_root.clone()],
            &stamped_snap,
            &scoped,
        ));

        // 3. Modifying the root directory invalidates its root stamp.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::create_dir_all(empty.join("Added")).unwrap();
        assert!(!is_fresh_for_roots(
            &[explicit_root, empty_root],
            &stamped_snap,
            &scoped,
        ));

        std::fs::remove_dir_all(dir).unwrap();
    }
}
