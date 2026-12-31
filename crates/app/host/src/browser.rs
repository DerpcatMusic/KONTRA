//! The browser's side on the control thread: the player's library roots,
//! scanned on a thread of their own into [`Catalog`], and [`Prefs`] kept between sessions.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use kontra_library::{
    Cache, Catalog, FolderHealth, Library, Prefs, Progress, Root, discover, index, path_identity,
};

const WATCH: Duration = Duration::from_secs(30);
const KEEP: Duration = Duration::from_secs(10);
const PEER_POLL: Duration = Duration::from_millis(20);
const MAX_PEER_POLLS: usize = 1_500;
const FOLDER: &str = "kontra-v3";

fn nki(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nki"))
}

fn open_read_shared(path: &Path) -> std::io::Result<std::fs::File> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        opts.share_mode(7);
    }
    opts.open(path)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    use std::io::Read as _;
    let mut file = open_read_shared(path).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn load_index_shared(path: &Path) -> Option<index::IndexSnapshot> {
    use std::io::Read as _;
    let mut file = open_read_shared(path).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    index::decode_snapshot(&bytes)
}

fn explicit_roots(roots: &[Root]) -> Vec<Root> {
    let mut out: Vec<Root> = roots
        .iter()
        .map(|r| Root {
            auto: false,
            ..r.clone()
        })
        .collect();
    kontra_library::normalize_roots(&mut out);
    out
}

/// What the scan thread does before the catalog scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Find {
    Nothing,
    Quick,
    AutoDetect,
    Machine,
}

#[derive(Debug)]
enum ScanTurn {
    Guard(std::fs::File),
    Busy,
    Unlocked,
}

struct Scanned {
    catalog: Catalog,
    detected: Option<Vec<Root>>,
    root_stamps: Vec<index::RootStamp>,
    moved: Vec<(PathBuf, PathBuf)>,
}

struct Running {
    progress: Arc<Progress>,
    find: Find,
    result: mpsc::Receiver<Scanned>,
}

/// One scanned folder as the editor lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderStatus {
    pub path: PathBuf,
    pub auto: bool,
    pub health: FolderHealth,
    pub libraries: usize,
    pub patches: usize,
    pub formats: Vec<(kontra_library::Format, usize, usize)>,
    pub summary: String,
    pub hint: Option<String>,
    pub problem: bool,
}

/// Structured per-format summary of a completed folder scan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanSummary {
    pub id: u64,
    pub root_name: String,
    pub total_libraries: usize,
    pub total_patches: usize,
    /// Per-format `(format, libraries, patches)` breakdown.
    pub by_format: Vec<(kontra_library::Format, usize, usize)>,
}

pub struct Browser {
    pub prefs: Prefs,
    saved_prefs: Prefs,
    pub catalog: Catalog,
    pub generation: u64,
    scan: Option<Running>,
    pending_scan: Option<Find>,
    root_stamps: Vec<index::RootStamp>,
    flatpak: Option<String>,
    prefs_path: Option<PathBuf>,
    cache_path: Option<PathBuf>,
    index_path: Option<PathBuf>,
    watch: (Option<mpsc::Receiver<bool>>, Instant),
    locating: Option<String>,
    last_added_root: Option<PathBuf>,
    scan_summary: Option<ScanSummary>,
    scan_summary_seq: u64,
    paused: bool,
    kept: Instant,
    scans: u64,
    saved: Arc<Mutex<(u64, bool)>>,
    worker_gate: Arc<Mutex<()>>,
    busy_waits: Arc<AtomicU64>,
    pub notices: Vec<String>,
    pub user: Option<PathBuf>,
    on_ready: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Browser {
    /// Opens prefs from `config` (falling back to v2's manual roots on first run),
    /// loads cached index entries strictly within explicit `prefs.roots` (ignoring
    /// legacy `prefs.found` auto roots), and schedules an initial scan only when
    /// explicit roots are not already covered by a fresh warm index.
    #[must_use]
    pub fn open(config: Option<&Path>, cache: Option<&Path>) -> Self {
        let prefs_path = config.map(|c| c.join(FOLDER).join("prefs.json"));
        let mut prefs: Prefs = prefs_path
            .as_deref()
            .and_then(read_json)
            .unwrap_or_else(|| Prefs {
                roots: config.map(v2_roots).unwrap_or_default(),
                ..Prefs::default()
            });
        let saved_prefs = prefs.clone();
        let normalized = prefs.normalize_roots();
        let active_roots = explicit_roots(&prefs.roots);
        let index_path = config.map(|c| c.join(FOLDER).join("library-index.json"));
        let snapshot = index_path.as_deref().and_then(load_index_shared);
        let libraries = snapshot
            .as_ref()
            .map(|s| index::in_scope(&s.libraries, &active_roots))
            .unwrap_or_default();
        let root_stamps = snapshot
            .as_ref()
            .map(|s| index::roots_in_scope(&s.roots, &active_roots))
            .unwrap_or_default();
        let needs_initial_scan = !active_roots.is_empty()
            && !snapshot
                .as_ref()
                .is_some_and(|s| index::is_fresh_for_roots(&active_roots, s, &libraries));
        let now = Instant::now();
        let mut browser = Self {
            prefs,
            saved_prefs,
            catalog: Catalog {
                libraries,
                ..Catalog::default()
            },
            generation: 1,
            scan: None,
            pending_scan: needs_initial_scan.then_some(Find::Nothing),
            root_stamps,
            flatpak: discover::flatpak_app(),
            prefs_path,
            cache_path: cache.map(|c| c.join(FOLDER).join("bank-cache.json")),
            index_path,
            watch: (None, now),
            locating: None,
            last_added_root: None,
            scan_summary: None,
            scan_summary_seq: 0,
            paused: false,
            kept: now,
            scans: 0,
            saved: Arc::default(),
            worker_gate: Arc::default(),
            busy_waits: Arc::default(),
            notices: Vec::new(),
            user: None,
            on_ready: None,
        };
        if normalized {
            browser.persist_prefs();
        }
        browser
    }

    /// Total background `kontra-scan` worker threads spawned by this [`Browser`].
    #[must_use]
    pub fn scan_spawns(&self) -> u64 {
        self.scans
    }

    #[cfg(test)]
    fn busy_waits(&self) -> u64 {
        self.busy_waits.load(Ordering::Acquire)
    }

    pub fn set_on_ready(&mut self, ready: impl Fn() + Send + Sync + 'static) {
        self.on_ready = Some(Arc::new(ready));
    }

    /// Rescans the user's explicit configured roots without broad discovery.
    ///
    /// Use [`Self::auto_detect`] for explicit opt-in folder auto-detection.
    pub fn discover(&mut self) {
        self.rescan();
    }

    /// Manually rescans the user's configured roots without broad discovery.
    pub fn refresh(&mut self) {
        self.rescan();
    }

    /// Opt-in bounded library folder auto-detection (routes to [`Self::auto_detect`]).
    pub fn scan_machine(&mut self) {
        self.auto_detect();
    }

    /// Search on request, respecting folders the user has removed.
    pub fn auto_detect(&mut self) {
        self.start(Find::AutoDetect);
    }

    pub fn cancel(&mut self) {
        let had_pending = self.pending_scan.take().is_some();
        if let Some(running) = self.scan.take() {
            running.progress.stop();
            self.generation += 1;
        } else if had_pending {
            self.generation += 1;
        }
    }

    pub fn pause(&mut self, on: bool) {
        self.paused = on;
        if let Some(running) = &self.scan {
            running.progress.pause(on);
        }
    }

    #[must_use]
    pub fn progress(&self) -> Option<(String, usize, usize, bool)> {
        let r = self.scan.as_ref()?;
        let root = r
            .progress
            .root
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let folder = root.file_name().map_or_else(
            || root.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        Some((
            folder,
            r.progress.files.load(Ordering::Relaxed),
            r.progress.found.load(Ordering::Relaxed),
            matches!(r.find, Find::Machine | Find::AutoDetect),
        ))
    }

    #[must_use]
    pub fn roots(&self) -> Vec<Root> {
        explicit_roots(&self.prefs.roots)
    }

    #[must_use]
    pub fn folders(&self) -> Vec<FolderStatus> {
        self.roots()
            .into_iter()
            .map(|root| {
                let root_id = path_identity(&root.path);
                let status = self
                    .catalog
                    .roots
                    .iter()
                    .find(|s| path_identity(&s.path) == root_id);
                if let Some(status) = status {
                    FolderStatus {
                        path: root.path,
                        auto: root.auto,
                        health: status.health(),
                        libraries: status.libraries,
                        patches: status.patches(),
                        formats: status.format_counts.clone(),
                        summary: status.summary(),
                        hint: status.hint(self.flatpak.as_deref()),
                        problem: status.error.is_some() || status.libraries == 0,
                    }
                } else if !root.path.exists() {
                    FolderStatus {
                        path: root.path,
                        auto: root.auto,
                        health: FolderHealth::Missing,
                        libraries: 0,
                        patches: 0,
                        formats: Vec::new(),
                        summary: "not found".to_owned(),
                        hint: None,
                        problem: true,
                    }
                } else {
                    let matching: Vec<Library> = self
                        .catalog
                        .libraries
                        .iter()
                        .filter(|l| root.contains_path(&l.dir))
                        .cloned()
                        .collect();
                    let formats = kontra_library::format_counts(&matching);
                    let patches = formats.iter().map(|(_, _, p)| *p).sum();
                    FolderStatus {
                        path: root.path,
                        auto: root.auto,
                        health: FolderHealth::Ok,
                        libraries: matching.len(),
                        patches,
                        formats,
                        summary: String::new(),
                        hint: None,
                        problem: false,
                    }
                }
            })
            .collect()
    }

    /// Most recent completed folder scan summary for the browser banner.
    #[must_use]
    pub fn scan_summary(&self) -> Option<&ScanSummary> {
        self.scan_summary.as_ref()
    }

    pub fn rescan(&mut self) {
        self.start(Find::Nothing);
    }

    fn start(&mut self, find: Find) {
        self.pending_scan = None;
        if let Some(running) = self.scan.take() {
            running.progress.stop();
        }
        let progress = Arc::new(Progress::default());
        progress.pause(self.paused);
        let (send, receive) = mpsc::channel();
        let (user, hidden) = (self.roots(), self.prefs.hidden.clone());
        let (cache_path, index_path) = (self.cache_path.clone(), self.index_path.clone());
        let mut previous = self.catalog.libraries.clone();
        let (scanning, on_ready) = (Arc::clone(&progress), self.on_ready.clone());
        self.scans += 1;
        let (scan, saved) = (self.scans, Arc::clone(&self.saved));
        let (worker_gate, busy_waits) =
            (Arc::clone(&self.worker_gate), Arc::clone(&self.busy_waits));
        let run_auto_detect = matches!(find, Find::AutoDetect | Find::Machine);
        let spawned = std::thread::Builder::new()
            .name("kontra-scan".into())
            .spawn(move || {
                if scanning.cancel.load(Ordering::Relaxed) {
                    return;
                }
                // Serialize this Browser's own superseded scan workers off-thread so a
                // newly spawned rescan never mistakes its own cancelling predecessor's
                // `scan.lock` descriptor for an external peer instance (`ScanTurn::Busy`).
                let _own_worker = worker_gate.lock().unwrap_or_else(PoisonError::into_inner);
                if scanning.cancel.load(Ordering::Relaxed) {
                    return;
                }
                let mut guard = None;
                if let Some(path) = index_path.as_deref() {
                    let mut busy_exhausted = false;
                    for _ in 0..3 {
                        if scanning.cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        match turn(path) {
                            ScanTurn::Guard(file) => {
                                guard = Some(file);
                                busy_exhausted = false;
                                break;
                            }
                            ScanTurn::Unlocked => {
                                busy_exhausted = false;
                                break;
                            }
                            ScanTurn::Busy => {
                                busy_exhausted = true;
                                busy_waits.fetch_add(1, Ordering::Release);
                                let peer_snapshot = wait_for_peer_scan(path, &scanning);
                                if scanning.cancel.load(Ordering::Relaxed) {
                                    return;
                                }
                                if !run_auto_detect && let Some(snapshot) = peer_snapshot {
                                    let libraries = index::in_scope(&snapshot.libraries, &user);
                                    if index::is_fresh_for_roots(&user, &snapshot, &libraries) {
                                        let root_stamps =
                                            index::roots_in_scope(&snapshot.roots, &user);
                                        let _ = send.send(Scanned {
                                            catalog: Catalog {
                                                libraries,
                                                ..Catalog::default()
                                            },
                                            detected: None,
                                            root_stamps,
                                            moved: Vec::new(),
                                        });
                                        if let Some(ready) = &on_ready {
                                            ready();
                                        }
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    if busy_exhausted {
                        return;
                    }
                }
                if let Some(saved_snapshot) = index_path.as_deref().and_then(load_index_shared)
                    && !saved_snapshot.libraries.is_empty()
                {
                    previous = saved_snapshot.libraries;
                }
                let (detected_now, roots) = if run_auto_detect {
                    let detected = discover::auto_detect(&user, &scanning);
                    if scanning.cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let mut merged = discover::merge(&user, &detected, &hidden);
                    let accepted = merged.iter().filter(|r| r.auto).cloned().collect();
                    for root in &mut merged {
                        root.auto = false;
                    }
                    (Some(accepted), merged)
                } else {
                    (None, user)
                };
                index::retain_in_scope(&mut previous, &roots);
                scanning.folders.store(0, Ordering::Relaxed);
                scanning.found.store(0, Ordering::Relaxed);
                let mut cache = cache_path.as_deref().map(Cache::load).unwrap_or_default();
                cache.retain_in_scope(&roots);
                #[cfg(feature = "compat")]
                cache.invalidate_protected(kontra_format_uvi::has_cached_key);
                let Some(mut catalog) = kontra_library::scan_incremental(
                    &roots,
                    &scanning,
                    &mut cache,
                    &inspect_bank,
                    &previous,
                ) else {
                    return;
                };
                if scanning.cancel.load(Ordering::Relaxed) {
                    return;
                }
                let moved = index::reconcile(&previous, &mut catalog, &roots);
                let root_stamps: Vec<index::RootStamp> = catalog
                    .roots
                    .iter()
                    .map(|r| index::RootStamp {
                        path: r.path.clone(),
                        stamp: r.stamp,
                    })
                    .collect();
                if let Some(path) = &cache_path {
                    let _ = path.parent().map(std::fs::create_dir_all);
                    let _ = cache.save(path);
                }
                if let Some(path) = &index_path {
                    save_index(&saved, (scan, true), path, &catalog.libraries, &root_stamps);
                }
                drop(guard);
                let _ = send.send(Scanned {
                    catalog,
                    detected: detected_now,
                    root_stamps,
                    moved,
                });
                if let Some(ready) = &on_ready {
                    ready();
                }
            });
        if spawned.is_ok() {
            self.scan = Some(Running {
                progress,
                find,
                result: receive,
            });
        }
    }

    pub fn poll(&mut self) -> bool {
        if let Some(find) = self.pending_scan.take() {
            self.start(find);
        }
        self.watch_disk();
        let Some(running) = self.scan.as_ref() else {
            return false;
        };
        let scanned = match running.result.try_recv() {
            Ok(scanned) => scanned,
            Err(t) => {
                // An opt-in search only gains new roots after successful completion.
                let mut partial = running.progress.take_partial();
                if matches!(running.find, Find::AutoDetect | Find::Machine) {
                    index::retain_in_scope(&mut partial, &self.roots());
                }
                for library in &partial {
                    match self
                        .catalog
                        .libraries
                        .iter_mut()
                        .find(|l| l.dir == library.dir)
                    {
                        Some(old) => *old = library.clone(),
                        None => self.catalog.libraries.push(library.clone()),
                    }
                }
                if !partial.is_empty() && self.kept.elapsed() >= KEEP {
                    self.kept = Instant::now();
                    self.keep();
                }
                if matches!(t, mpsc::TryRecvError::Disconnected) {
                    self.scan = None;
                }
                self.generation += u64::from(!partial.is_empty());
                return !partial.is_empty();
            }
        };
        self.scan = None;
        self.watch.1 = Instant::now();
        for (from, to) in scanned.moved {
            self.relink(from, to);
        }
        if let Some(id) = self.locating.take()
            && let Some(l) = scanned.catalog.by_id(&id).filter(|l| l.offline.is_some())
        {
            self.notices.push(format!(
                "{} is not in that folder (it holds another library, or none); it is still missing",
                l.name
            ));
        }
        self.root_stamps = scanned.root_stamps;
        if let Some(detected) = scanned.detected {
            let before_ids: HashSet<PathBuf> = self
                .roots()
                .into_iter()
                .map(|r| path_identity(&r.path))
                .collect();
            for mut root in detected {
                root.auto = false;
                self.prefs.unhide_root(&root.path);
                let id = path_identity(&root.path);
                if !self
                    .prefs
                    .roots
                    .iter()
                    .any(|r| path_identity(&r.path) == id)
                {
                    self.prefs.roots.push(root);
                }
            }
            self.prefs.normalize_roots();
            self.changed();
            let after_ids: HashSet<PathBuf> = self
                .roots()
                .into_iter()
                .map(|r| path_identity(&r.path))
                .collect();
            let added = after_ids.difference(&before_ids).count();
            let notice = match added {
                0 if after_ids.is_empty() => {
                    "No library folders were detected; use Add Folder… to pick one.".to_owned()
                }
                0 => "All detected library folders are already added".to_owned(),
                1 => "Added 1 folder".to_owned(),
                n => format!("Added {n} folders"),
            };
            self.notices.push(notice);
        }
        let mut catalog = scanned.catalog;
        self.with_user(&mut catalog);
        let added_root = self.last_added_root.take();
        let summary_updated = if let Some(root_path) = added_root {
            let root_name = root_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| root_path.display().to_string());
            let (total_libraries, by_format) =
                if let Some(status) = catalog.roots.iter().find(|r| r.path == root_path) {
                    (status.libraries, status.format_counts.clone())
                } else {
                    let matching: Vec<Library> = catalog
                        .libraries
                        .iter()
                        .filter(|l| l.dir.starts_with(&root_path))
                        .cloned()
                        .collect();
                    (matching.len(), kontra_library::format_counts(&matching))
                };
            let total_patches = by_format.iter().map(|(_, _, p)| *p).sum();
            self.scan_summary_seq += 1;
            self.scan_summary = Some(ScanSummary {
                id: self.scan_summary_seq,
                root_name,
                total_libraries,
                total_patches,
                by_format,
            });
            true
        } else if !catalog.roots.is_empty() && catalog != self.catalog {
            let (root_name, total_libraries, by_format) = if let [only] = catalog.roots.as_slice() {
                let name = only
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| only.path.display().to_string());
                (name, only.libraries, only.format_counts.clone())
            } else {
                let by_fmt = kontra_library::format_counts(&catalog.libraries);
                (
                    format!("{} folders", catalog.roots.len()),
                    catalog.libraries.len(),
                    by_fmt,
                )
            };
            let total_patches = by_format.iter().map(|(_, _, p)| *p).sum();
            self.scan_summary_seq += 1;
            self.scan_summary = Some(ScanSummary {
                id: self.scan_summary_seq,
                root_name,
                total_libraries,
                total_patches,
                by_format,
            });
            true
        } else {
            false
        };
        if catalog == self.catalog && !summary_updated {
            return false;
        }
        self.catalog = catalog;
        self.generation += 1;
        true
    }

    fn keep(&self) {
        let Some(path) = self.index_path.clone() else {
            return;
        };
        let libraries = self.catalog.libraries.clone();
        let (scan, saved) = (self.scans, Arc::clone(&self.saved));
        let _ = std::thread::Builder::new()
            .name("kontra-index".into())
            .spawn(move || {
                let guard = match turn(&path) {
                    ScanTurn::Guard(file) => Some(file),
                    ScanTurn::Unlocked => None,
                    ScanTurn::Busy => return,
                };
                save_index(&saved, (scan, false), &path, &libraries, &[]);
                drop(guard);
            });
    }

    pub fn set_user(&mut self, folder: PathBuf) {
        self.user = Some(folder);
        self.user_changed();
    }

    pub fn user_changed(&mut self) {
        let mut catalog = std::mem::take(&mut self.catalog);
        self.with_user(&mut catalog);
        self.catalog = catalog;
        self.generation += 1;
    }

    fn with_user(&self, catalog: &mut Catalog) {
        let kontakt = self.kontakt();
        for l in &mut catalog.libraries {
            l.presets.retain(|p| {
                ![&self.user, &kontakt]
                    .iter()
                    .any(|f| f.as_ref().is_some_and(|f| p.starts_with(f)))
            });
            if let Some(user) = &self.user {
                l.presets.extend(crate::presets::list(user, &l.name));
            }
            #[cfg(feature = "compat")]
            if let Some(kontakt) = &kontakt {
                let instruments = l.presets.iter().filter(|p| nki(p)).map(PathBuf::as_path);
                l.presets
                    .extend(kontra_library::presets::snapshots(kontakt, instruments));
            }
        }
    }

    #[must_use]
    pub fn kontakt(&self) -> Option<PathBuf> {
        #[cfg(feature = "compat")]
        {
            self.prefs.kontakt_snapshots.clone().or_else(|| {
                self.user
                    .as_ref()
                    .and_then(|_| kontra_library::presets::kontakt_folder())
            })
        }
        #[cfg(not(feature = "compat"))]
        {
            self.prefs.kontakt_snapshots.clone()
        }
    }

    #[must_use]
    pub fn instruments(&self) -> Vec<PathBuf> {
        self.catalog
            .libraries
            .iter()
            .flat_map(|l| l.presets.iter().filter(|p| nki(p)))
            .cloned()
            .collect()
    }

    #[must_use]
    pub fn scanning(&self) -> bool {
        self.scan.is_some() || self.pending_scan.is_some()
    }

    #[must_use]
    pub fn preset(&self, library: usize, preset: usize) -> Option<PathBuf> {
        self.catalog
            .libraries
            .get(library)?
            .presets
            .get(preset)
            .cloned()
    }

    pub fn loaded(&mut self, path: &Path) {
        let was_protected = self
            .find(path)
            .and_then(|(l, _)| self.catalog.libraries.get(l))
            .or_else(|| self.catalog.of(path))
            .or_else(|| self.catalog.libraries.iter().find(|l| l.dir == path))
            .is_some_and(|l| l.protection.is_protected());
        self.prefs.loaded(path);
        self.changed();
        if was_protected {
            self.rescan();
        }
    }

    pub fn star(&mut self, library: usize, on: bool) {
        if let Some(dir) = self.catalog.libraries.get(library).map(|l| l.dir.clone()) {
            self.prefs.star(&dir, on);
            self.changed();
        }
    }

    pub fn star_preset(&mut self, library: usize, preset: usize, on: bool) {
        if let Some(path) = self.preset(library, preset) {
            self.prefs.star(&path, on);
            self.changed();
        }
    }

    pub fn relink(&mut self, from: PathBuf, to: PathBuf) {
        let follow = |p: &mut PathBuf| {
            if let Ok(rest) = p.strip_prefix(&from) {
                *p = to.join(rest);
            }
        };
        self.prefs.recent.iter_mut().for_each(follow);
        dedup_paths_keep_first(&mut self.prefs.recent);
        self.prefs.starred.iter_mut().for_each(follow);
        dedup_paths_keep_first(&mut self.prefs.starred);
        self.prefs.moved.retain(|(f, _)| *f != from);
        self.prefs.moved.push((from, to));
        self.changed();
    }

    #[must_use]
    pub fn identities(&self) -> Vec<(String, PathBuf, bool)> {
        self.catalog
            .libraries
            .iter()
            .map(|l| (l.id.clone(), l.dir.clone(), l.offline.is_none()))
            .collect()
    }

    pub fn locate(&mut self, library: usize, folder: PathBuf) {
        let Some(l) = self.catalog.libraries.get(library) else {
            return;
        };
        self.locating = Some(l.id.clone());
        let single = l
            .presets
            .first()
            .and_then(|p| p.strip_prefix(&l.dir).ok())
            .is_some_and(|rel| folder.join(rel).exists());
        if self.roots().iter().any(|r| r.contains_path(&folder)) {
            self.rescan();
        } else {
            self.push_root(folder, single);
        }
    }

    fn push_root(&mut self, path: PathBuf, single: bool) {
        self.prefs.add_root(Root {
            path,
            single,
            auto: false,
        });
        self.changed();
        self.rescan();
    }

    fn watch_disk(&mut self) {
        if let Some(changed) = self.watch.0.as_ref().and_then(|r| r.try_recv().ok()) {
            self.watch.0 = None;
            if changed && self.scan.is_none() {
                self.rescan();
            }
        }
        if self.scan.is_some()
            || self.pending_scan.is_some()
            || self.watch.0.is_some()
            || self.watch.1.elapsed() < WATCH
        {
            return;
        }
        self.watch.1 = Instant::now();
        let roots = if !self.catalog.roots.is_empty() {
            self.catalog.roots.clone()
        } else {
            self.root_stamps
                .iter()
                .map(|r| kontra_library::RootStatus {
                    path: r.path.clone(),
                    stamp: r.stamp,
                    ..kontra_library::RootStatus::default()
                })
                .collect()
        };
        if self.catalog.libraries.is_empty() && roots.is_empty() {
            return;
        }
        let seen = Catalog {
            libraries: self
                .catalog
                .libraries
                .iter()
                .map(|l| Library {
                    dir: l.dir.clone(),
                    offline: l.offline.clone(),
                    stamps: l.stamps.clone(),
                    ..Library::default()
                })
                .collect(),
            issues: Vec::new(),
            roots,
        };
        let (send, receive) = mpsc::channel();
        if std::thread::Builder::new()
            .name("kontra-watch".into())
            .spawn(move || {
                let _ = send.send(index::stale(&seen));
            })
            .is_ok()
        {
            self.watch.0 = Some(receive);
        }
    }

    pub fn add_root(&mut self, path: PathBuf) {
        self.last_added_root = Some(path.clone());
        self.push_root(path, false);
    }

    pub fn new_parts(&mut self, next_channel: bool, own_output: bool) {
        (self.prefs.next_channel, self.prefs.own_output) = (next_channel, own_output);
        self.changed();
    }

    pub fn remove_root(&mut self, n: usize) {
        let Some(root) = self.roots().into_iter().nth(n) else {
            return;
        };
        let id = path_identity(&root.path);
        self.prefs.roots.retain(|r| path_identity(&r.path) != id);
        self.prefs.found.retain(|r| path_identity(&r.path) != id);
        // Always record in `hidden` so matching auto/registered roots never resurrect on refresh.
        self.prefs.hide_root(root.path);
        self.prefs.normalize_roots();
        let active = self.roots();
        index::retain_in_scope(&mut self.catalog.libraries, &active);
        self.root_stamps = index::roots_in_scope(&self.root_stamps, &active);
        self.changed();
        self.rescan();
    }

    /// Atomically replaces the folder at unified slot `index` with `new_path`:
    /// preserves slot order for user roots, un-hides `new_path`, hides the old
    /// path so it stays excluded after normalization, and relinks moved libraries
    /// when the old folder is missing so starred/recent presets survive moves.
    pub fn replace_root(&mut self, index: usize, new_path: PathBuf) {
        let Some(old) = self.roots().into_iter().nth(index) else {
            return;
        };
        let old_id = path_identity(&old.path);
        let new_id = path_identity(&new_path);
        self.prefs.unhide_root(&new_path);
        if let Some(pos) = self
            .prefs
            .roots
            .iter()
            .position(|r| path_identity(&r.path) == old_id)
        {
            self.prefs.replace_root(pos, new_path.clone());
        } else {
            self.prefs.roots.push(Root {
                path: new_path.clone(),
                single: false,
                auto: false,
            });
        }
        self.prefs
            .found
            .retain(|r| path_identity(&r.path) != old_id);
        if old_id != new_id {
            self.prefs.hide_root(old.path.clone());
        }
        self.prefs.normalize_roots();
        if old_id != new_id && !old.path.exists() {
            self.relink(old.path, new_path.clone());
        }
        let active = self.roots();
        index::retain_in_scope(&mut self.catalog.libraries, &active);
        self.root_stamps = index::roots_in_scope(&self.root_stamps, &active);
        self.last_added_root = Some(new_path);
        self.changed();
        self.rescan();
    }

    pub fn set_kontakt(&mut self, folder: PathBuf) {
        self.prefs.kontakt_snapshots = Some(folder);
        self.changed();
        self.user_changed();
    }

    /// Resets the custom Kontakt snapshot folder override back to automatic detection.
    pub fn clear_kontakt_snapshots(&mut self) {
        if self.prefs.kontakt_snapshots.take().is_some() {
            self.changed();
            self.user_changed();
        }
    }

    #[must_use]
    pub fn recent(&self) -> Vec<(usize, usize)> {
        self.prefs
            .recent
            .iter()
            .filter_map(|path| self.find(path))
            .collect()
    }

    #[must_use]
    pub fn find(&self, path: &Path) -> Option<(usize, usize)> {
        self.catalog
            .libraries
            .iter()
            .enumerate()
            .find_map(|(library, l)| Some((library, l.presets.iter().position(|p| p == path)?)))
    }

    #[must_use]
    pub fn theme(&self) -> BTreeMap<String, String> {
        self.theme_path()
            .as_deref()
            .and_then(read_json)
            .unwrap_or_default()
    }

    pub fn set_theme(&mut self, tokens: &BTreeMap<String, String>) {
        let Some(path) = self.theme_path() else {
            return;
        };
        let lock = match lock_prefs(&path) {
            Ok(lock) => lock,
            Err(err) => {
                self.record_save_error(&path, &err);
                return;
            }
        };
        let mut merged = read_json::<BTreeMap<String, String>>(&path).unwrap_or_default();
        for (k, v) in tokens {
            merged.insert(k.clone(), v.clone());
        }
        if let Err(err) = save(&path, &merged) {
            self.record_save_error(&path, &err);
        }
        drop(lock);
    }

    fn theme_path(&self) -> Option<PathBuf> {
        Some(self.prefs_path.as_ref()?.with_file_name("theme.json"))
    }

    fn record_save_error(&mut self, path: &Path, err: &str) {
        let msg = format!("Could not save {}: {err}", path.display());
        eprintln!("kontra: {msg}");
        self.notices.push(msg);
    }

    fn persist_prefs(&mut self) {
        let Some(path) = self.prefs_path.clone() else {
            return;
        };
        let lock = match lock_prefs(&path) {
            Ok(lock) => lock,
            Err(err) => {
                self.record_save_error(&path, &err);
                return;
            }
        };
        let mut merged = read_json::<Prefs>(&path).unwrap_or_else(|| self.prefs.clone());
        merge_changed_prefs(&self.saved_prefs, &self.prefs, &mut merged);
        match save(&path, &merged) {
            Ok(()) => {
                self.prefs = merged;
                self.saved_prefs = self.prefs.clone();
            }
            Err(err) => self.record_save_error(&path, &err),
        }
        drop(lock);
    }

    fn changed(&mut self) {
        self.generation += 1;
        self.persist_prefs();
    }
}

fn inspect_bank(b: &Path) -> Result<kontra_library::BankListing, kontra_library::BankError> {
    if b.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("sf2") || e.eq_ignore_ascii_case("sf3"))
    {
        return kontra_format_sf2::list_presets(b)
            .map(|list| kontra_library::BankListing {
                presets: list
                    .into_iter()
                    .map(|p| {
                        let trimmed = p.name.trim();
                        let safe = if trimmed.is_empty() {
                            "Preset".to_string()
                        } else {
                            trimmed.replace(['/', '\\'], "-")
                        };
                        format!("{:03}:{:03} {safe}.sf2p", p.bank, p.program)
                    })
                    .collect(),
                protection: kontra_library::ProtectionStatus::Open,
            })
            .map_err(|e| kontra_library::BankError::failed(e.to_string()));
    }
    #[cfg(feature = "compat")]
    {
        kontra_format_uvi::inspect_programs(b)
            .map(|(presets, protection)| kontra_library::BankListing {
                presets,
                protection,
            })
            .map_err(|e| match e.protection() {
                Some(status) => kontra_library::BankError::protected(status.clone()),
                None if e.what == "unsupported" => {
                    kontra_library::BankError::unsupported(e.to_string())
                }
                None => kontra_library::BankError::failed(e.to_string()),
            })
    }
    #[cfg(not(feature = "compat"))]
    {
        Err(kontra_library::BankError::unsupported(format!(
            "{}: unsupported bank format in core mode",
            b.display()
        )))
    }
}

fn save(path: &Path, value: &impl serde::Serialize) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    moose_core::file::write(path, json).map_err(|e| e.to_string())
}

fn lock_prefs(path: &Path) -> Result<std::fs::File, String> {
    let lock_path = path.with_file_name("prefs.lock");
    let file = open_lock_file(&lock_path)
        .map_err(|e| format!("could not open lock {}: {e}", lock_path.display()))?;
    file.lock()
        .map_err(|e| format!("could not lock {}: {e}", lock_path.display()))?;
    Ok(file)
}

/// 3-way set merge by canonical path identity: applies additions and removals
/// between `base` and `local` onto `disk` without clobbering concurrent edits.
fn merge_paths_3way(base: &[PathBuf], local: &[PathBuf], disk: &mut Vec<PathBuf>) {
    if local == base {
        return;
    }
    let local_ids: HashSet<PathBuf> = local.iter().map(|p| path_identity(p)).collect();
    let base_ids: HashSet<PathBuf> = base.iter().map(|p| path_identity(p)).collect();
    let removed: HashSet<PathBuf> = base_ids.difference(&local_ids).cloned().collect();
    disk.retain(|p| !removed.contains(&path_identity(p)));
    let mut disk_ids: HashSet<PathBuf> = disk.iter().map(|p| path_identity(p)).collect();
    for p in local {
        let id = path_identity(p);
        if !base_ids.contains(&id) && disk_ids.insert(id) {
            disk.push(p.clone());
        }
    }
}

/// 3-way root-list merge by canonical path identity: preserves local slot order
/// when `disk` matches `base`, otherwise applies per-root add/update/remove deltas.
fn merge_roots_3way(base: &[Root], local: &[Root], disk: &mut Vec<Root>) {
    if local == base {
        return;
    }
    if disk.as_slice() == base {
        disk.clear();
        disk.extend_from_slice(local);
        return;
    }
    let local_ids: HashSet<PathBuf> = local.iter().map(|r| path_identity(&r.path)).collect();
    let base_by_id: BTreeMap<PathBuf, &Root> =
        base.iter().map(|r| (path_identity(&r.path), r)).collect();
    let removed: HashSet<PathBuf> = base_by_id
        .keys()
        .filter(|id| !local_ids.contains(*id))
        .cloned()
        .collect();
    disk.retain(|r| !removed.contains(&path_identity(&r.path)));
    for r in local {
        let id = path_identity(&r.path);
        let unchanged = base_by_id.get(&id).is_some_and(|b| *b == r);
        if unchanged {
            continue;
        }
        if let Some(existing) = disk.iter_mut().find(|d| path_identity(&d.path) == id) {
            *existing = r.clone();
        } else {
            disk.push(r.clone());
        }
    }
}

/// Deduplicates `paths` in place by canonical [`path_identity`], retaining the first occurrence.
fn dedup_paths_keep_first(paths: &mut Vec<PathBuf>) {
    let mut seen: HashSet<PathBuf> = HashSet::with_capacity(paths.len());
    paths.retain(|p| seen.insert(path_identity(p)));
}

/// Rewrites `paths` in place for newly added/changed `(from, to)` library relinks,
/// deduplicating by canonical identity while keeping the first (most recent) occurrence.
fn apply_moved_relinks(paths: &mut Vec<PathBuf>, moves: &[&(PathBuf, PathBuf)]) {
    for p in paths.iter_mut() {
        for &(from, to) in moves {
            if let Ok(rest) = p.strip_prefix(from) {
                *p = to.join(rest);
            }
        }
    }
    dedup_paths_keep_first(paths);
}

/// 3-way MRU merge for `recent` (newest-first, capped at 32 entries):
/// - Preserves in-place MRU ordering across library relinks (`[A, old/B, C] -> [A, new/B, C]`).
/// - Deduplicates `base`, `local`, and `disk` by canonical identity (retaining the first
///   occurrence) before promotion detection so relink destination collisions never trigger
///   false head promotions.
/// - Distinguishes tail capacity eviction (`local.len() >= RECENT_CAP` past the last
///   non-promoted `base` entry) from explicit removal so a stale instance never drops an
///   entry concurrently promoted on disk.
fn merge_recent_3way(
    base: &[PathBuf],
    local: &[PathBuf],
    disk: &mut Vec<PathBuf>,
    moved_deltas: &[&(PathBuf, PathBuf)],
) {
    const RECENT_CAP: usize = 32;
    let mut base_eff = base.to_vec();
    apply_moved_relinks(&mut base_eff, moved_deltas);
    apply_moved_relinks(disk, moved_deltas);
    let mut local_eff = local.to_vec();
    dedup_paths_keep_first(&mut local_eff);
    let local = local_eff.as_slice();
    if local == base_eff.as_slice() {
        disk.truncate(RECENT_CAP);
        return;
    }

    let base_pos: BTreeMap<PathBuf, usize> = base_eff
        .iter()
        .enumerate()
        .map(|(i, p)| (path_identity(p), i))
        .collect();
    let local_base_idx: Vec<Option<usize>> = local
        .iter()
        .map(|p| base_pos.get(&path_identity(p)).copied())
        .collect();

    // Walk backwards to split `local` into:
    // - `promoted_head = local[..split]`: entries loaded/promoted at the MRU head;
    // - `body = local[split..]`: remaining entries in original `base` relative order
    //   (including any in-place relink replacements sitting between surviving `base` entries).
    let mut min_base_idx = usize::MAX;
    let mut max_body_base_idx: Option<usize> = None;
    let mut split = local.len();
    for (i, &bi) in local_base_idx.iter().enumerate().rev() {
        if let Some(bi) = bi {
            if bi < min_base_idx {
                min_base_idx = bi;
                max_body_base_idx = Some(max_body_base_idx.map_or(bi, |m| m.max(bi)));
                split = i;
            } else {
                break;
            }
        }
    }
    let (promoted_head, body) = local.split_at_checked(split).unwrap_or((local, &[]));
    let body_base_idx = local_base_idx.get(split..).unwrap_or_default();

    // Remove only explicitly deleted `base` entries; entries past `max_body_base_idx` when
    // `local` hit `RECENT_CAP` were tail-evicted by local capacity truncation, not deleted.
    let local_ids: HashSet<PathBuf> = local.iter().map(|p| path_identity(p)).collect();
    let mut removed: HashSet<PathBuf> = HashSet::new();
    for (bi, p) in base_eff.iter().enumerate() {
        let id = path_identity(p);
        if !local_ids.contains(&id) {
            let capacity_evicted =
                local.len() >= RECENT_CAP && max_body_base_idx.is_none_or(|max_bi| bi > max_bi);
            if !capacity_evicted {
                removed.insert(id);
            }
        }
    }
    disk.retain(|p| !removed.contains(&path_identity(p)));

    // Apply any in-place body replacements (e.g. relinks without `moved`) adjacent to their
    // surviving anchor so they keep their original MRU rank instead of jumping to index 0.
    for (offset, p) in body.iter().enumerate() {
        if body_base_idx.get(offset).copied().flatten().is_some() {
            continue;
        }
        let id = path_identity(p);
        if disk.iter().any(|d| path_identity(d) == id) {
            continue;
        }
        let prev_slice = body.get(..offset).unwrap_or_default();
        let next_slice = body.get(offset + 1..).unwrap_or_default();
        let insert_at = prev_slice
            .iter()
            .rev()
            .find_map(|prev| {
                let prev_id = path_identity(prev);
                disk.iter()
                    .position(|d| path_identity(d) == prev_id)
                    .map(|idx| idx + 1)
            })
            .or_else(|| {
                next_slice.iter().find_map(|next| {
                    let next_id = path_identity(next);
                    disk.iter().position(|d| path_identity(d) == next_id)
                })
            })
            .unwrap_or(disk.len());
        disk.insert(insert_at, p.clone());
    }

    // Prepend locally-promoted/loaded head items in newest-first order.
    for p in promoted_head.iter().rev() {
        let id = path_identity(p);
        disk.retain(|d| path_identity(d) != id);
        disk.insert(0, p.clone());
    }
    disk.truncate(RECENT_CAP);
}

/// 3-way merge for `(old, new)` library relink pairs keyed by `path_identity(&old)`.
fn merge_moved_3way(
    base: &[(PathBuf, PathBuf)],
    local: &[(PathBuf, PathBuf)],
    disk: &mut Vec<(PathBuf, PathBuf)>,
) {
    if local == base {
        return;
    }
    let local_keys: HashSet<PathBuf> = local.iter().map(|(o, _)| path_identity(o)).collect();
    let base_map: BTreeMap<PathBuf, &PathBuf> =
        base.iter().map(|(o, n)| (path_identity(o), n)).collect();
    let removed: HashSet<PathBuf> = base_map
        .keys()
        .filter(|k| !local_keys.contains(*k))
        .cloned()
        .collect();
    disk.retain(|(o, _)| !removed.contains(&path_identity(o)));
    for (old, new) in local {
        let key = path_identity(old);
        if base_map.get(&key).is_some_and(|b| *b == new) {
            continue;
        }
        if let Some((_, dst)) = disk.iter_mut().find(|(o, _)| path_identity(o) == key) {
            dst.clone_from(new);
        } else {
            disk.push((old.clone(), new.clone()));
        }
    }
}

/// Applies 3-way deltas (`base` -> `local`) onto locked `disk` state so
/// concurrent KONTRA instances never clobber each other's unrelated edits or
/// independent additions to collections (`roots`, `starred`, `recent`, `hidden`, etc.).
fn merge_changed_prefs(base: &Prefs, local: &Prefs, disk: &mut Prefs) {
    let roots_changed = local.roots != base.roots;
    let found_changed = local.found != base.found;
    let hidden_changed = local.hidden != base.hidden;
    let base_moved: BTreeMap<PathBuf, &PathBuf> = base
        .moved
        .iter()
        .map(|(o, n)| (path_identity(o), n))
        .collect();
    let new_moves: Vec<&(PathBuf, PathBuf)> = local
        .moved
        .iter()
        .filter(|(o, n)| {
            base_moved
                .get(&path_identity(o))
                .is_none_or(|prev| *prev != n)
        })
        .collect();
    merge_roots_3way(&base.roots, &local.roots, &mut disk.roots);
    merge_paths_3way(&base.starred, &local.starred, &mut disk.starred);
    merge_recent_3way(&base.recent, &local.recent, &mut disk.recent, &new_moves);
    if local.next_channel != base.next_channel {
        disk.next_channel = local.next_channel;
    }
    if local.own_output != base.own_output {
        disk.own_output = local.own_output;
    }
    if local.kontakt_snapshots != base.kontakt_snapshots {
        disk.kontakt_snapshots.clone_from(&local.kontakt_snapshots);
    }
    merge_moved_3way(&base.moved, &local.moved, &mut disk.moved);
    merge_roots_3way(&base.found, &local.found, &mut disk.found);
    merge_paths_3way(&base.hidden, &local.hidden, &mut disk.hidden);
    if roots_changed || found_changed || hidden_changed {
        disk.normalize_roots();
    }
}

fn save_index(
    saved: &Mutex<(u64, bool)>,
    at: (u64, bool),
    path: &Path,
    libraries: &[Library],
    roots: &[index::RootStamp],
) {
    let mut last = saved.lock().unwrap_or_else(PoisonError::into_inner);
    if at >= *last {
        let _ = index::save_with_roots(path, libraries, roots);
        *last = at;
    }
}

fn open_lock_file(path: &Path) -> std::io::Result<std::fs::File> {
    let _ = path.parent().map(std::fs::create_dir_all);
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        opts.share_mode(7);
    }
    opts.open(path)
}

fn turn(index: &Path) -> ScanTurn {
    let path = index.with_file_name("scan.lock");
    let Ok(file) = open_lock_file(&path) else {
        return ScanTurn::Unlocked;
    };
    match file.try_lock() {
        Ok(()) => ScanTurn::Guard(file),
        Err(std::fs::TryLockError::WouldBlock) => ScanTurn::Busy,
        Err(std::fs::TryLockError::Error(_)) => ScanTurn::Unlocked,
    }
}

fn wait_for_peer_scan(index: &Path, scanning: &Progress) -> Option<index::IndexSnapshot> {
    let lock_path = index.with_file_name("scan.lock");
    for _ in 0..MAX_PEER_POLLS {
        if scanning.cancel.load(Ordering::Relaxed) {
            return None;
        }
        if let Ok(file) = open_lock_file(&lock_path)
            && file.try_lock_shared().is_ok()
        {
            let snapshot = load_index_shared(index);
            let _ = file.unlock();
            return snapshot;
        }
        std::thread::sleep(PEER_POLL);
    }
    if scanning.cancel.load(Ordering::Relaxed) {
        None
    } else {
        load_index_shared(index)
    }
}

fn v2_roots(config: &Path) -> Vec<Root> {
    #[derive(serde::Deserialize)]
    struct V2 {
        #[serde(default)]
        roots: Vec<Root>,
    }
    read_json::<V2>(&config.join("kontra").join("settings.json"))
        .map(|v| v.roots)
        .unwrap_or_default()
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod tests {
    use super::*;

    #[test]
    fn a_first_run_starts_from_v2s_roots_and_keeps_its_own_prefs() {
        let dir = std::env::temp_dir().join(format!("kontra-browser-{}", std::process::id()));
        let v2 = dir.join("kontra");
        std::fs::create_dir_all(&v2).unwrap();
        std::fs::write(
            v2.join("settings.json"),
            r#"{"version": 2, "roots": [{"path": "/nowhere/Kontakt", "single": false}]}"#,
        )
        .unwrap();
        let mut b = Browser::open(Some(&dir), None);
        assert_eq!(b.prefs.roots.len(), 1);
        b.add_root("/nowhere/UVI".into());
        let again = Browser::open(Some(&dir), None);
        assert_eq!(again.prefs.roots.len(), 2, "v3 keeps its own prefs");
        let v2_after = std::fs::read_to_string(v2.join("settings.json")).unwrap();
        assert!(!v2_after.contains("UVI"), "v2's settings are never written");
        b.remove_root(0);
        let roots = Browser::open(Some(&dir), None).prefs.roots.clone();
        assert_eq!(roots.len(), 1, "a removed folder stays removed");
        assert_eq!(roots[0].path, Path::new("/nowhere/UVI"));
        // Kontakt's snapshot folder, once chosen, is the one read from then on.
        b.set_kontakt("/nowhere/User Content".into());
        let mut again = Browser::open(Some(&dir), None);
        assert_eq!(
            again.kontakt().as_deref(),
            Some(Path::new("/nowhere/User Content"))
        );
        // The colours: saved apart, and not undone by another prefs save.
        assert!(again.theme().is_empty(), "no colours saved yet");
        let tokens = BTreeMap::from([("accent".to_owned(), "#ff8000".to_owned())]);
        again.set_theme(&tokens);
        b.set_kontakt("/nowhere/Other".into());
        assert_eq!(Browser::open(Some(&dir), None).theme(), tokens);
        drop((b, again));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Legacy `prefs.found` auto roots are ignored on launch; explicit roots
    /// report their status (including missing) and removing/re-adding updates hidden state.
    #[test]
    fn legacy_found_roots_ignored_on_launch_and_explicit_missing_root_removable() {
        let dir = std::env::temp_dir().join(format!("kontra-browser-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let prefs = dir.join(FOLDER);
        std::fs::create_dir_all(&prefs).unwrap();
        let gone = dir.join("unmounted");
        let legacy_auto = dir.join("legacy-auto");
        std::fs::create_dir_all(&legacy_auto).unwrap();
        let json = serde_json::json!({
            "roots": [{ "path": gone }],
            "found": [{ "path": legacy_auto }]
        });
        std::fs::write(prefs.join("prefs.json"), json.to_string()).unwrap();
        let mut b = Browser::open(Some(&dir), None);
        for _ in 0..5000 {
            if !b.poll() && !b.scanning() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let folders = b.folders();
        assert_eq!(folders.len(), 1, "only explicit roots are active on launch");
        assert_eq!(folders[0].path, gone);
        assert!(!folders[0].auto && folders[0].problem);
        assert_eq!(folders[0].summary, "not found");
        b.remove_root(0);
        let again = Browser::open(Some(&dir), None);
        assert!(again.roots().is_empty(), "a removed folder stays removed");
        assert_eq!(again.prefs.hidden, std::slice::from_ref(&gone));
        b.add_root(gone.clone());
        assert!(b.prefs.hidden.is_empty(), "adding a folder unhides it");
        assert!(!b.roots()[0].auto);
        drop((b, again));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A running scan's mid-scan save never lands after its final one; the
    /// next scan's do.
    #[test]
    fn a_mid_scan_save_never_lands_after_the_final_one() {
        let dir = std::env::temp_dir().join(format!("kontra-saves-{}", std::process::id()));
        let path = dir.join("library-index.json");
        let saved = Mutex::new((0, false));
        let named = |name: &str| {
            vec![Library {
                dir: Path::new("/libs").join(name),
                name: name.into(),
                ..Library::default()
            }]
        };
        let landed = || load_index_shared(&path).unwrap().libraries.remove(0).name;
        save_index(&saved, (1, true), &path, &named("Final"), &[]);
        save_index(&saved, (1, false), &path, &named("Partial"), &[]);
        assert_eq!(landed(), "Final");
        save_index(&saved, (2, false), &path, &named("Next"), &[]);
        assert_eq!(landed(), "Next");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One scan at a time holds the scan lock; another handle (another
    /// instance or process) gets `ScanTurn::Busy` without blocking.
    #[test]
    fn one_scan_holds_the_disk_at_a_time() {
        let dir = std::env::temp_dir().join(format!("kontra-turn-{}", std::process::id()));
        let index = dir.join("library-index.json");
        let ScanTurn::Guard(held) = turn(&index) else {
            panic!("expected exclusive ScanTurn::Guard");
        };
        assert!(
            matches!(turn(&index), ScanTurn::Busy),
            "a second scan sees Busy via try_lock instead of blocking"
        );
        let other = open_lock_file(&dir.join("scan.lock")).unwrap();
        assert!(other.try_lock().is_err(), "a second scan waits");
        drop(held);
        assert!(
            matches!(turn(&index), ScanTurn::Guard(_)),
            "its turn once the first ends"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Opening the browser and calling `discover()` (as `plugin::browse` does)
    /// spawns only a single `kontra-scan` thread instead of double-spawning;
    /// when another instance holds `scan.lock` (`ScanTurn::Busy`), the second
    /// browser skips walking the disk unlocked, reloads `library-index.json`
    /// once the active scanner releases `scan.lock`, and cancels promptly.
    #[test]
    fn single_spawn_open_and_busy_lock_reloads_peer_index_without_unlocked_scan() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-busy-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = dir.join("cfg");
        let disk_lib = dir.join("OnDiskShouldNotWalk");
        std::fs::create_dir_all(&disk_lib).unwrap();
        std::fs::write(disk_lib.join("tone.sfz"), "<region> sample=*sine key=60\n").unwrap();
        let prefs_dir = cfg.join(FOLDER);
        std::fs::create_dir_all(&prefs_dir).unwrap();
        std::fs::write(
            prefs_dir.join("prefs.json"),
            serde_json::json!({
                "roots": [{ "path": dir, "single": false }]
            })
            .to_string(),
        )
        .unwrap();

        // 1. Single-spawn proof: open() + set_on_ready() + add_root()/rescan() spawns 1 thread total.
        {
            let mut single = Browser::open(Some(&cfg), None);
            assert_eq!(single.scan_spawns(), 0, "open() defers thread spawn");
            assert!(single.scanning(), "initial scan is pending");
            single.rescan();
            assert_eq!(
                single.scan_spawns(),
                1,
                "open() followed by rescan()/discover() must spawn exactly 1 thread"
            );
            single.cancel();
        }

        // 2. ScanTurn::Busy cancellation responsiveness while peer holds lock.
        let index_path = prefs_dir.join("library-index.json");
        let ScanTurn::Guard(peer_lock) = turn(&index_path) else {
            panic!("expected peer ScanTurn::Guard");
        };
        {
            let mut cancelled = Browser::open(Some(&cfg), None);
            cancelled.rescan();
            assert_eq!(cancelled.scan_spawns(), 1);
            let wait_deadline = Instant::now() + Duration::from_secs(5);
            while cancelled.busy_waits() == 0 && Instant::now() < wait_deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(cancelled.busy_waits(), 1, "entered ScanTurn::Busy");
            let t0 = Instant::now();
            cancelled.cancel();
            assert!(
                t0.elapsed() < Duration::from_millis(200),
                "cancelling a Busy scan must not block on scan.lock"
            );
        }

        // 3. ScanTurn::Busy skips unlocked disk walk and reloads peer's saved index once unlocked.
        let mut follower = Browser::open(Some(&cfg), None);
        follower.rescan();
        assert_eq!(follower.scan_spawns(), 1);
        let wait_deadline = Instant::now() + Duration::from_secs(5);
        while follower.busy_waits() == 0 && Instant::now() < wait_deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(follower.busy_waits(), 1, "follower observed ScanTurn::Busy");

        let peer_libs = vec![
            Library {
                id: "peer:1".into(),
                name: "PeerIndexedLibrary".into(),
                dir: dir.join("PeerIndexedLibrary"),
                presets: vec![dir.join("PeerIndexedLibrary/Lead.sfz")],
                ..Library::default()
            },
            Library {
                id: "peer:unrelated".into(),
                name: "UnrelatedOutsideScope".into(),
                dir: PathBuf::from("/unrelated/OutsideScope"),
                presets: vec![PathBuf::from("/unrelated/OutsideScope/Leak.sfz")],
                ..Library::default()
            },
        ];
        index::save(&index_path, &peer_libs).unwrap();
        drop(peer_lock);

        let deadline = Instant::now() + Duration::from_secs(5);
        while follower.scanning() && Instant::now() < deadline {
            follower.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        follower.poll();
        assert!(
            !follower.scanning(),
            "follower scan completed after peer unlock"
        );
        let names: Vec<&str> = follower
            .catalog
            .libraries
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["PeerIndexedLibrary"],
            "Busy follower must adopt in-scope peer libraries without unlocked disk walk or leaking unrelated libraries"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A scan that finds what is already listed changes nothing the editor
    /// shows (the plugin's idle-tick test raced the first scan).
    #[test]
    fn a_scan_that_finds_nothing_new_moves_no_generation() {
        let mut b = Browser::open(None, None);
        let before = b.generation;
        for _ in 0..5000 {
            if !b.poll() && !b.scanning() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!b.scanning(), "the scan finished");
        assert_eq!(b.generation, before);
    }

    /// A library shows as soon as the scan catalogues it, in place of the one
    /// listed in its folder, before the scan ends; dropping the browser
    /// stops the scan.
    #[test]
    fn libraries_show_while_the_scan_runs() {
        let mut b = Browser::open(None, None);
        b.catalog.libraries = vec![Library {
            dir: "/libs/Old".into(),
            name: "Old".into(),
            ..Library::default()
        }];
        let progress = Arc::new(Progress::default());
        let (_send, result) = mpsc::channel();
        b.scan = Some(Running {
            progress: Arc::clone(&progress),
            find: Find::Nothing,
            result,
        });
        let before = b.generation;
        for (dir, name) in [("/libs/Old", "Old, rescanned"), ("/libs/New", "New")] {
            (progress.partial.lock().unwrap()).push(Library {
                dir: dir.into(),
                name: name.into(),
                ..Library::default()
            });
        }
        assert!(b.poll(), "the catalogued libraries show");
        let names: Vec<_> = b
            .catalog
            .libraries
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(names, ["Old, rescanned", "New"]);
        assert!(b.generation > before);
        assert!(!b.poll(), "nothing new since");
        assert!(b.scanning());
        *progress.root.lock().unwrap() = "/libs/New".into();
        assert_eq!(
            b.progress().map(|p| p.0).as_deref(),
            Some("New"),
            "the folder it is in"
        );
        b.cancel();
        assert_eq!(b.progress(), None, "a canceled scan shows no line");
        assert!(progress.cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn busy_follower_falls_back_to_local_scan_when_peer_cancels_or_leaves_corrupt_index() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-fallback-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = dir.join("cfg");
        let disk_lib = dir.join("FallbackScannedLib");
        std::fs::create_dir_all(&disk_lib).unwrap();
        std::fs::write(
            disk_lib.join("tone.sfz"),
            "<region> sample=*sine key=60
",
        )
        .unwrap();
        let prefs_dir = cfg.join(FOLDER);
        std::fs::create_dir_all(&prefs_dir).unwrap();
        std::fs::write(
            prefs_dir.join("prefs.json"),
            serde_json::json!({
                "roots": [{ "path": dir, "single": false }]
            })
            .to_string(),
        )
        .unwrap();

        let index_path = prefs_dir.join("library-index.json");
        // Simulate a peer holding scan.lock that aborts/crashes leaving a corrupt or missing index.
        std::fs::write(&index_path, b"{corrupt-partial-json").unwrap();
        assert!(
            load_index_shared(&index_path).is_none(),
            "corrupt library-index.json must return None rather than Some(vec![])"
        );
        let ScanTurn::Guard(peer_lock) = turn(&index_path) else {
            panic!("expected peer ScanTurn::Guard");
        };

        let mut follower = Browser::open(Some(&cfg), None);
        follower.catalog.libraries = vec![Library {
            id: "seed:1".into(),
            name: "PreExistingCatalogEntry".into(),
            dir: PathBuf::from("/seed/PreExisting"),
            ..Library::default()
        }];
        follower.rescan();
        let wait_deadline = Instant::now() + Duration::from_secs(5);
        while follower.busy_waits() == 0 && Instant::now() < wait_deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(follower.busy_waits(), 1, "follower observed ScanTurn::Busy");
        drop(peer_lock);

        let deadline = Instant::now() + Duration::from_secs(5);
        while follower.scanning() && Instant::now() < deadline {
            follower.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        follower.poll();
        assert!(!follower.scanning(), "follower fallback scan must finish");
        let names: Vec<&str> = follower
            .catalog
            .libraries
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["FallbackScannedLib"],
            "follower must fall back to scanning disk when peer index is missing/corrupt instead of wiping catalog to []"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rapid_back_to_back_add_root_never_poisons_index_or_self_locks() {
        let base = std::env::temp_dir().join(format!(
            "kontra-browser-rapid-roots-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        for round in 0..25 {
            let dir = base.join(format!("r{round}"));
            let _ = std::fs::remove_dir_all(&dir);
            let hdd = dir.join("hdd/Strings");
            let ssd = dir.join("ssd");
            std::fs::create_dir_all(&hdd).unwrap();
            std::fs::create_dir_all(&ssd).unwrap();
            std::fs::write(hdd.join("x.sfz"), "<region> sample=*sine key=60\n").unwrap();

            let mut b = Browser::open(Some(&dir.join("config")), None);
            b.add_root(dir.join("hdd"));
            b.add_root(dir.join("ssd"));

            let deadline = Instant::now() + Duration::from_secs(5);
            while b.scanning() && Instant::now() < deadline {
                b.poll();
                std::thread::sleep(Duration::from_micros(250));
            }
            b.poll();
            assert!(!b.scanning(), "round {round}: scan did not settle");
            assert_eq!(
                b.busy_waits(),
                0,
                "round {round}: cancelling own prior scan must not trigger ScanTurn::Busy"
            );
            assert_eq!(
                b.catalog.libraries.len(),
                1,
                "round {round}: cancelled first scan must never save an empty library-index.json"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn add_root_populates_per_format_scan_summary() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-summary-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let libs = dir.join("Libraries");
        let sfz = libs.join("SFZ/VCSL/Strings");
        let ample = libs.join("Ample/AGM");
        std::fs::create_dir_all(&sfz).unwrap();
        std::fs::create_dir_all(&ample).unwrap();
        std::fs::write(sfz.join("Violin.sfz"), "<region> sample=*sine key=60\n").unwrap();
        std::fs::write(sfz.join("Cello.sfz"), "<region> sample=*sine key=48\n").unwrap();
        std::fs::write(ample.join("AGM_DBConfig.cf"), "<DBConfigs/>").unwrap();

        let mut b = Browser::open(Some(&dir.join("cfg")), None);
        b.add_root(libs.clone());
        let deadline = Instant::now() + Duration::from_secs(5);
        while b.scanning() && Instant::now() < deadline {
            b.poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        b.poll();
        let summary = b
            .scan_summary()
            .expect("add_root completion must populate scan_summary");
        assert_eq!(summary.root_name, "Libraries");
        assert_eq!(summary.total_libraries, 2);
        assert_eq!(summary.total_patches, 3);
        assert!(
            summary
                .by_format
                .contains(&(kontra_library::Format::Sfz, 1, 2)),
            "expected SFZ (1 lib, 2 patches) in {:?}",
            summary.by_format
        );
        assert!(
            summary
                .by_format
                .contains(&(kontra_library::Format::Ample, 1, 1)),
            "expected Ample (1 lib, 1 patch) in {:?}",
            summary.by_format
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_normalizes_legacy_overlapping_roots_and_persists_cleanup() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-normalize-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let prefs_dir = dir.join(FOLDER);
        std::fs::create_dir_all(&prefs_dir).unwrap();
        std::fs::write(
            prefs_dir.join("prefs.json"),
            serde_json::json!({
                "roots": [
                    { "path": "/storage/Libraries", "single": false },
                    { "path": "/storage/Libraries/Kontakt", "single": false },
                    { "path": "/storage/Libraries/UVI", "single": false },
                    { "path": "/storage/Libraries/", "single": false }
                ],
                "found": [
                    { "path": "/storage/Libraries/SFZ", "single": false }
                ]
            })
            .to_string(),
        )
        .unwrap();

        let b = Browser::open(Some(&dir), None);
        assert_eq!(b.prefs.roots.len(), 1);
        assert_eq!(b.prefs.roots[0].path, Path::new("/storage/Libraries"));
        assert!(b.prefs.found.is_empty());

        let reloaded = Browser::open(Some(&dir), None);
        assert_eq!(reloaded.prefs.roots.len(), 1);
        assert!(reloaded.prefs.found.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_root_preserves_order_unhides_and_relinks_moved() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-replace-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = dir.join("cfg");
        let a = dir.join("A");
        let old_b = dir.join("B_missing");
        let new_b = dir.join("B_moved");
        let c = dir.join("C");
        let c_new = dir.join("C_new");
        for d in [&a, &new_b, &c, &c_new] {
            std::fs::create_dir_all(d).unwrap();
        }

        let mut b = Browser::open(Some(&cfg), None);
        b.prefs.roots = vec![
            Root {
                path: a.clone(),
                single: false,
                auto: false,
            },
            Root {
                path: old_b.clone(),
                single: false,
                auto: false,
            },
            Root {
                path: c.clone(),
                single: false,
                auto: false,
            },
        ];
        b.prefs.found = vec![Root {
            path: c.clone(),
            single: false,
            auto: true,
        }];
        let old_preset = old_b.join("Strings/Violin.sfz");
        b.prefs.star(&old_b.join("Strings"), true);
        b.prefs.loaded(&old_preset);
        b.prefs.hide_root(new_b.clone());

        // Replace missing user root at slot 1: preserves slot order, un-hides new_b, relinks starred/recent!
        b.replace_root(1, new_b.clone());
        let user_paths: Vec<&Path> = b.prefs.roots.iter().map(|r| r.path.as_path()).collect();
        assert_eq!(
            user_paths,
            [a.as_path(), new_b.as_path(), c.as_path()],
            "replace_root must preserve user slot order"
        );
        assert!(
            !b.prefs
                .hidden
                .iter()
                .any(|h| path_identity(h) == path_identity(&new_b)),
            "replace_root must un-hide new path"
        );
        assert!(
            b.prefs.starred(&new_b.join("Strings")),
            "starred library must relink when old root is missing"
        );
        assert_eq!(
            b.prefs.recent.first().map(PathBuf::as_path),
            Some(new_b.join("Strings/Violin.sfz").as_path()),
            "recent preset must relink when old root is missing"
        );

        // Replacing a root that also existed in legacy `prefs.found` prunes and hides the old path.
        b.replace_root(2, c_new.clone());
        assert!(
            b.roots()
                .iter()
                .any(|r| path_identity(&r.path) == path_identity(&c_new) && !r.auto),
            "replaced root must remain an explicit user root"
        );
        assert!(
            !b.roots()
                .iter()
                .any(|r| path_identity(&r.path) == path_identity(&c)),
            "old root must stay removed"
        );
        assert!(
            b.prefs
                .hidden
                .iter()
                .any(|h| path_identity(h) == path_identity(&c)),
            "old path matching legacy found must be recorded in prefs.hidden"
        );

        // Clear Kontakt snapshot override works cleanly.
        b.set_kontakt(dir.join("CustomSnapshots"));
        assert!(b.prefs.kontakt_snapshots.is_some());
        b.clear_kontakt_snapshots();
        assert!(b.prefs.kontakt_snapshots.is_none());

        b.cancel();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_root_never_resurrects_ghost_matching_legacy_found_root() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-no-ghost-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let shared = dir.join("Native Instruments");
        std::fs::create_dir_all(&shared).unwrap();

        let mut b = Browser::open(Some(&dir.join("cfg")), None);
        b.prefs.roots = vec![Root {
            path: shared.clone(),
            single: false,
            auto: false,
        }];
        b.prefs.found = vec![Root {
            path: shared.clone(),
            single: false,
            auto: true,
        }];

        // Removing the user root that also exists in legacy `found` must prune and hide it.
        b.remove_root(0);
        assert!(
            b.roots().is_empty(),
            "removed root must not resurrect from legacy found: {:?}",
            b.roots()
        );
        assert!(b.prefs.found.is_empty());
        assert!(
            b.prefs
                .hidden
                .iter()
                .any(|h| path_identity(h) == path_identity(&shared))
        );
        b.cancel();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_instances_merge_disjoint_prefs_theme_keys_and_surface_write_errors() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-concurrent-prefs-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut inst_a = Browser::open(Some(&dir), None);
        let mut inst_b = Browser::open(Some(&dir), None);

        // Instance A changes MIDI/output prefs while Instance B changes snapshot folder.
        inst_a.new_parts(true, true);
        inst_b.set_kontakt(PathBuf::from("/nowhere/PeerSnapshots"));

        let reloaded = Browser::open(Some(&dir), None);
        assert!(
            reloaded.prefs.next_channel && reloaded.prefs.own_output,
            "Instance B save must not clobber Instance A's MIDI/output prefs"
        );
        assert_eq!(
            reloaded.kontakt().as_deref(),
            Some(Path::new("/nowhere/PeerSnapshots")),
            "Instance B's snapshot folder must persist alongside Instance A's prefs"
        );

        // Theme saves merge keys rather than dropping unrelated peer keys.
        inst_a.set_theme(&BTreeMap::from([("accent".into(), "#112233".into())]));
        inst_b.set_theme(&BTreeMap::from([("warning".into(), "#ffaa00".into())]));
        let theme = Browser::open(Some(&dir), None).theme();
        assert_eq!(theme.get("accent").map(String::as_str), Some("#112233"));
        assert_eq!(theme.get("warning").map(String::as_str), Some("#ffaa00"));

        // Two stale instances independently starring different items must preserve BOTH stars.
        let mut star_a = Browser::open(Some(&dir), None);
        let mut star_b = Browser::open(Some(&dir), None);
        let lib_a = PathBuf::from("/nowhere/StarredLibA");
        let lib_b = PathBuf::from("/nowhere/StarredLibB");
        star_a.prefs.star(&lib_a, true);
        star_a.changed();
        star_b.prefs.star(&lib_b, true);
        star_b.changed();
        let after_stars = Browser::open(Some(&dir), None);
        assert!(
            after_stars.prefs.starred(&lib_a) && after_stars.prefs.starred(&lib_b),
            "concurrent starring must preserve both items: {:?}",
            after_stars.prefs.starred
        );

        // Two stale instances independently adding different roots must preserve BOTH roots.
        let mut root_a = Browser::open(Some(&dir), None);
        let mut root_b = Browser::open(Some(&dir), None);
        root_a.add_root(PathBuf::from("/nowhere/RootA"));
        root_b.add_root(PathBuf::from("/nowhere/RootB"));
        let after_roots = Browser::open(Some(&dir), None);
        let root_paths: Vec<&Path> = after_roots
            .prefs
            .roots
            .iter()
            .map(|r| r.path.as_path())
            .collect();
        assert!(
            root_paths.contains(&Path::new("/nowhere/RootA"))
                && root_paths.contains(&Path::new("/nowhere/RootB")),
            "concurrent add_root must preserve both roots: {root_paths:?}"
        );

        // Lock failure (prefs.lock occupied by a directory) must NOT fall back to unlocked writes.
        let locked_dir = dir.join("lock-blocked");
        let lock_as_dir = locked_dir.join(FOLDER).join("prefs.lock");
        std::fs::create_dir_all(&lock_as_dir).unwrap();
        let mut blocked = Browser::open(Some(&locked_dir), None);
        blocked.new_parts(true, true);
        blocked.set_theme(&BTreeMap::from([("accent".into(), "#445566".into())]));
        assert!(
            !locked_dir.join(FOLDER).join("prefs.json").exists(),
            "prefs.json must not be written when lock acquisition fails"
        );
        assert!(
            !locked_dir.join(FOLDER).join("theme.json").exists(),
            "theme.json must not be written when lock acquisition fails"
        );
        assert!(
            blocked
                .notices
                .iter()
                .any(|n| n.contains("Could not save") && n.contains("lock")),
            "lock failure must surface notice, got {:?}",
            blocked.notices
        );

        // Write failure (target path occupied by a directory) surfaces a notice instead of failing silently.
        let bad_dir = dir.join("unwritable");
        let prefs_as_dir = bad_dir.join(FOLDER).join("prefs.json");
        std::fs::create_dir_all(&prefs_as_dir).unwrap();
        let mut broken = Browser::open(Some(&bad_dir), None);
        broken.new_parts(true, false);
        assert!(
            broken
                .notices
                .iter()
                .any(|n| n.contains("Could not save") && n.contains("prefs.json")),
            "expected write failure notice, got {:?}",
            broken.notices
        );

        drop((
            inst_a,
            inst_b,
            reloaded,
            star_a,
            star_b,
            after_stars,
            root_a,
            root_b,
            after_roots,
            blocked,
            broken,
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prefs_recent_merge_preserves_relink_order_and_ignores_stale_capacity_eviction() {
        let dir =
            std::env::temp_dir().join(format!("kontra-recent-merge-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // (a) Relinking `[A, old/B, C]` -> `[A, new/B, C]` must preserve in-place order
        //     without promoting `new/B` ahead of `A` (both solo and with a concurrent peer load).
        let a = PathBuf::from("/nowhere/LibA/a.nki");
        let old_root = PathBuf::from("/nowhere/OldB");
        let new_root = PathBuf::from("/nowhere/NewB");
        let old_b = old_root.join("b.nki");
        let new_b = new_root.join("b.nki");
        let c = PathBuf::from("/nowhere/LibC/c.nki");
        let peer_x = PathBuf::from("/nowhere/LibX/x.nki");

        let mut seed = Browser::open(Some(&dir), None);
        seed.prefs.loaded(&c);
        seed.prefs.loaded(&old_b);
        seed.prefs.loaded(&a);
        seed.changed();
        assert_eq!(seed.prefs.recent, vec![a.clone(), old_b.clone(), c.clone()]);

        // Solo relink: `[A, old/B, C]` -> `[A, new/B, C]`
        let mut solo = Browser::open(Some(&dir), None);
        solo.relink(old_root.clone(), new_root.clone());
        let after_solo = Browser::open(Some(&dir), None);
        assert_eq!(
            after_solo.prefs.recent,
            vec![a.clone(), new_b.clone(), c.clone()],
            "relinking must preserve in-place MRU order [A, new/B, C]"
        );

        // Concurrent relink: peer loads `X` while stale instance relinks `NewB -> NewerB`.
        let newer_root = PathBuf::from("/nowhere/NewerB");
        let newer_b = newer_root.join("b.nki");
        let mut relinker = Browser::open(Some(&dir), None);
        let mut peer = Browser::open(Some(&dir), None);
        peer.prefs.loaded(&peer_x);
        peer.changed();
        relinker.relink(new_root.clone(), newer_root.clone());
        let after_concurrent_relink = Browser::open(Some(&dir), None);
        assert_eq!(
            after_concurrent_relink.prefs.recent,
            vec![peer_x.clone(), a.clone(), newer_b.clone(), c.clone()],
            "concurrent relink must keep peer head X and preserve [A, newer/B, C] order"
        );

        // (b) Stale local capacity eviction must NOT delete an entry concurrently promoted on disk.
        let cap_dir = dir.join("cap");
        std::fs::create_dir_all(&cap_dir).unwrap();
        let mut full = Browser::open(Some(&cap_dir), None);
        // Load 32 items so `recent = [item_0, item_1, ..., item_31]` (item_31 at the tail).
        let items: Vec<PathBuf> = (0..32)
            .map(|i| PathBuf::from(format!("/nowhere/Cap/item_{i:02}.nki")))
            .collect();
        for p in items.iter().rev() {
            full.prefs.loaded(p);
        }
        full.changed();
        let tail_item = items.last().unwrap().clone();
        assert_eq!(full.prefs.recent.len(), 32);
        assert_eq!(full.prefs.recent.last(), Some(&tail_item));

        let mut stale_a = Browser::open(Some(&cap_dir), None);
        let mut peer_b = Browser::open(Some(&cap_dir), None);
        // Peer B promotes the tail entry (`tail_item`) to index 0 on disk.
        peer_b.prefs.loaded(&tail_item);
        peer_b.changed();
        // Stale A loads a brand-new preset, locally evicting `tail_item` off its 32-item tail.
        let brand_new = PathBuf::from("/nowhere/Cap/brand_new.nki");
        stale_a.prefs.loaded(&brand_new);
        assert!(!stale_a.prefs.recent.contains(&tail_item));
        stale_a.changed();

        let merged = Browser::open(Some(&cap_dir), None);
        assert_eq!(merged.prefs.recent.len(), 32);
        assert_eq!(
            merged.prefs.recent.first(),
            Some(&brand_new),
            "local newly loaded entry must sit at the MRU head"
        );
        assert_eq!(
            merged.prefs.recent.get(1),
            Some(&tail_item),
            "stale capacity eviction must not delete concurrently promoted tail entry"
        );

        // (c) Concurrent relink destination collision: base `[A, old/B, new/B]`, disk
        //     `[X, A, old/B, new/B]`, stale instance relinks `old -> new` -> `[X, A, new/B]`.
        let col_dir = dir.join("collision");
        std::fs::create_dir_all(&col_dir).unwrap();
        let mut col_seed = Browser::open(Some(&col_dir), None);
        col_seed.prefs.loaded(&new_b);
        col_seed.prefs.loaded(&old_b);
        col_seed.prefs.loaded(&a);
        col_seed.changed();
        assert_eq!(
            col_seed.prefs.recent,
            vec![a.clone(), old_b.clone(), new_b.clone()]
        );

        let mut col_relinker = Browser::open(Some(&col_dir), None);
        let mut col_peer = Browser::open(Some(&col_dir), None);
        col_peer.prefs.loaded(&peer_x);
        col_peer.changed();
        col_relinker.relink(old_root.clone(), new_root.clone());
        let after_collision = Browser::open(Some(&col_dir), None);
        assert_eq!(
            after_collision.prefs.recent,
            vec![peer_x.clone(), a.clone(), new_b.clone()],
            "relink destination collision must not promote [A, new/B] ahead of peer head X"
        );

        // Direct merge_recent_3way defense-in-depth with duplicate entries in `local`.
        let mv = (old_root, new_root);
        let base_dup = vec![a.clone(), old_b.clone(), new_b.clone()];
        let local_dup = vec![a.clone(), new_b.clone(), new_b.clone()];
        let mut disk_dup = vec![peer_x.clone(), a.clone(), old_b, new_b.clone()];
        merge_recent_3way(&base_dup, &local_dup, &mut disk_dup, &[&mv]);
        assert_eq!(
            disk_dup,
            vec![peer_x, a, new_b],
            "merge_recent_3way must deduplicate local before promotion detection"
        );

        drop((
            seed,
            solo,
            after_solo,
            relinker,
            peer,
            after_concurrent_relink,
            full,
            stale_a,
            peer_b,
            merged,
            col_seed,
            col_relinker,
            col_peer,
            after_collision,
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_uses_explicit_roots_only_and_skips_startup_scan_with_warm_legacy_index() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-explicit-warm-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = dir.join("cfg");
        let cache = dir.join("cache");
        let prefs_dir = cfg.join(FOLDER);
        std::fs::create_dir_all(&prefs_dir).unwrap();

        let explicit = dir.join("ExplicitRoot");
        let in_scope_lib = explicit.join("Strings");
        std::fs::create_dir_all(&in_scope_lib).unwrap();
        std::fs::write(in_scope_lib.join("Violin.sfz"), "<region> sample=*sine\n").unwrap();

        let legacy_roots: Vec<PathBuf> = (0..5)
            .map(|i| {
                let p = dir.join(format!("LegacyAuto{i}"));
                let lib = p.join(format!("LeakLib{i}"));
                std::fs::create_dir_all(&lib).unwrap();
                std::fs::write(lib.join("Leak.sfz"), "<region> sample=*sine\n").unwrap();
                p
            })
            .collect();

        std::fs::write(
            prefs_dir.join("prefs.json"),
            serde_json::json!({
                "roots": [{ "path": explicit, "single": false }],
                "found": legacy_roots
                    .iter()
                    .map(|p| serde_json::json!({ "path": p, "single": false }))
                    .collect::<Vec<_>>(),
            })
            .to_string(),
        )
        .unwrap();

        // Build a legacy v1 library-index.json (no `roots` field) containing both the
        // in-scope library (with real mtime stamp), a cached offline library inside the
        // explicit root, and unrelated libraries from all 5 legacy auto roots.
        let stamp = index::mtime(&in_scope_lib).unwrap();
        let mut legacy_libs = vec![
            Library {
                id: "dir:strings".into(),
                dir: in_scope_lib.clone(),
                name: "Strings".into(),
                presets: vec![in_scope_lib.join("Violin.sfz")],
                stamps: vec![(in_scope_lib.clone(), stamp)],
                ..Library::default()
            },
            Library {
                id: "dir:offline".into(),
                dir: explicit.join("OfflineDriveLib"),
                name: "OfflineDriveLib".into(),
                offline: Some("not found".into()),
                presets: vec![explicit.join("OfflineDriveLib/Pad.sfz")],
                ..Library::default()
            },
        ];
        for (i, lr) in legacy_roots.iter().enumerate() {
            let lib = lr.join(format!("LeakLib{i}"));
            let s = index::mtime(&lib).unwrap();
            legacy_libs.push(Library {
                id: format!("dir:leak{i}"),
                dir: lib.clone(),
                name: format!("LeakLib{i}"),
                presets: vec![lib.join("Leak.sfz")],
                stamps: vec![(lib, s)],
                ..Library::default()
            });
        }
        let index_path = prefs_dir.join("library-index.json");
        index::save(&index_path, &legacy_libs).unwrap();

        // Launch with warm legacy index: ONLY explicit root active, ONLY in-scope libraries
        // (including cached offline info) visible, ZERO startup scans!
        let mut b = Browser::open(Some(&cfg), Some(&cache));
        assert_eq!(b.roots().len(), 1);
        assert_eq!(b.roots()[0].path, explicit);
        assert_eq!(b.folders().len(), 1);
        assert!(!b.scanning(), "warm index must not schedule a startup scan");
        assert!(!b.poll());
        assert_eq!(
            b.scan_spawns(),
            0,
            "warm launch must spawn zero scan threads"
        );
        let mut names: Vec<&str> = b
            .catalog
            .libraries
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["OfflineDriveLib", "Strings"],
            "cached out-of-scope rows must not leak into catalog; cached offline info stays"
        );
        let offline = b
            .catalog
            .libraries
            .iter()
            .find(|l| l.name == "OfflineDriveLib")
            .unwrap();
        assert_eq!(offline.offline.as_deref(), Some("not found"));

        // Manual refresh scans ONLY the explicit root (never legacy prefs.found) and
        // prunes out-of-scope rows from the saved index.
        b.refresh();
        let deadline = Instant::now() + Duration::from_secs(5);
        while b.scanning() && Instant::now() < deadline {
            b.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        b.poll();
        assert!(!b.scanning());
        let mut after_refresh: Vec<&str> = b
            .catalog
            .libraries
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        after_refresh.sort_unstable();
        assert_eq!(after_refresh, ["OfflineDriveLib", "Strings"]);
        let saved_snap = load_index_shared(&index_path).unwrap();
        assert_eq!(saved_snap.libraries.len(), 2);
        assert_eq!(saved_snap.roots.len(), 1);
        assert_eq!(saved_snap.roots[0].path, explicit);

        // Second launch with pruned stamped index also spawns zero startup scans.
        let mut relaunched = Browser::open(Some(&cfg), Some(&cache));
        assert!(!relaunched.scanning());
        assert!(!relaunched.poll());
        assert_eq!(relaunched.scan_spawns(), 0);
        assert_eq!(relaunched.catalog.libraries.len(), 2);

        drop((b, relaunched));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_with_no_explicit_roots_does_not_scan_or_leak_cached_libraries() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-empty-explicit-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = dir.join("cfg");
        let prefs_dir = cfg.join(FOLDER);
        std::fs::create_dir_all(&prefs_dir).unwrap();
        let legacy = dir.join("LegacyAuto");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(
            prefs_dir.join("prefs.json"),
            serde_json::json!({
                "roots": [],
                "found": [{ "path": legacy, "single": false }]
            })
            .to_string(),
        )
        .unwrap();
        index::save(
            &prefs_dir.join("library-index.json"),
            &[Library {
                id: "dir:leak".into(),
                dir: legacy.join("Leak"),
                name: "Leak".into(),
                ..Library::default()
            }],
        )
        .unwrap();

        let mut b = Browser::open(Some(&cfg), None);
        assert!(b.roots().is_empty());
        assert!(b.folders().is_empty());
        assert!(b.catalog.libraries.is_empty());
        assert!(!b.scanning());
        assert!(!b.poll());
        assert_eq!(b.scan_spawns(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn busy_follower_ignores_unrelated_peer_index_and_scans_own_explicit_root() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-peer-scope-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = dir.join("cfg");
        let own_root = dir.join("OwnRoot");
        let own_lib = own_root.join("OwnLib");
        std::fs::create_dir_all(&own_lib).unwrap();
        std::fs::write(own_lib.join("Lead.sfz"), "<region> sample=*sine\n").unwrap();

        let prefs_dir = cfg.join(FOLDER);
        std::fs::create_dir_all(&prefs_dir).unwrap();
        std::fs::write(
            prefs_dir.join("prefs.json"),
            serde_json::json!({
                "roots": [{ "path": own_root, "single": false }]
            })
            .to_string(),
        )
        .unwrap();

        let index_path = prefs_dir.join("library-index.json");
        let ScanTurn::Guard(peer_lock) = turn(&index_path) else {
            panic!("expected peer ScanTurn::Guard");
        };

        let mut follower = Browser::open(Some(&cfg), None);
        follower.rescan();
        let wait_deadline = Instant::now() + Duration::from_secs(5);
        while follower.busy_waits() == 0 && Instant::now() < wait_deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(follower.busy_waits(), 1);

        // Peer writes ONLY an unrelated library outside `own_root`, then unlocks.
        index::save_with_roots(
            &index_path,
            &[Library {
                id: "peer:other".into(),
                dir: PathBuf::from("/unrelated/OtherLib"),
                name: "OtherLib".into(),
                presets: vec![PathBuf::from("/unrelated/OtherLib/Other.sfz")],
                ..Library::default()
            }],
            &[index::RootStamp {
                path: PathBuf::from("/unrelated"),
                stamp: None,
            }],
        )
        .unwrap();
        drop(peer_lock);

        let deadline = Instant::now() + Duration::from_secs(5);
        while follower.scanning() && Instant::now() < deadline {
            follower.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        follower.poll();
        assert!(!follower.scanning());
        let names: Vec<&str> = follower
            .catalog
            .libraries
            .iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["OwnLib"],
            "follower must not leak unrelated peer index and must scan its own uncovered explicit root"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_detect_completion_adds_detected_folders_to_explicit_roots_and_persists() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-browser-autodetect-optin-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cfg = dir.join("cfg");
        let detected_root = dir.join("DetectedLibs");
        let detected_lib = detected_root.join("Brass");
        std::fs::create_dir_all(&detected_lib).unwrap();
        std::fs::write(detected_lib.join("Horn.sfz"), "<region> sample=*sine\n").unwrap();

        let mut b = Browser::open(Some(&cfg), None);
        assert!(b.roots().is_empty());

        let (send, recv) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        b.scan = Some(Running {
            progress,
            find: Find::AutoDetect,
            result: recv,
        });
        let stamp = index::mtime(&detected_lib).unwrap();
        let root_stamp = index::mtime(&detected_root);
        let lib = Library {
            id: "dir:brass".into(),
            dir: detected_lib.clone(),
            name: "Brass".into(),
            presets: vec![detected_lib.join("Horn.sfz")],
            stamps: vec![(detected_lib, stamp)],
            ..Library::default()
        };
        index::save_with_roots(
            &cfg.join(FOLDER).join("library-index.json"),
            std::slice::from_ref(&lib),
            &[index::RootStamp {
                path: detected_root.clone(),
                stamp: root_stamp,
            }],
        )
        .unwrap();
        send.send(Scanned {
            catalog: Catalog {
                libraries: vec![lib],
                ..Catalog::default()
            },
            detected: Some(vec![Root {
                path: detected_root.clone(),
                single: false,
                auto: false,
            }]),
            root_stamps: vec![index::RootStamp {
                path: detected_root.clone(),
                stamp: root_stamp,
            }],
            moved: Vec::new(),
        })
        .unwrap();

        assert!(b.poll());
        assert_eq!(b.roots().len(), 1);
        assert_eq!(b.roots()[0].path, detected_root);
        assert!(!b.roots()[0].auto);
        assert!(b.notices.iter().any(|n| n == "Added 1 folder"));

        // Persists across restart as an explicit root with warm index (zero startup scan).
        let mut reloaded = Browser::open(Some(&cfg), None);
        assert_eq!(reloaded.roots().len(), 1);
        assert_eq!(reloaded.roots()[0].path, detected_root);
        assert_eq!(reloaded.catalog.libraries.len(), 1);
        assert!(!reloaded.scanning());
        assert!(!reloaded.poll());
        assert_eq!(reloaded.scan_spawns(), 0);

        drop((b, reloaded));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
