//! The browser's side on the control thread: the player's library roots,
//! scanned on a thread of their own into [`Catalog`], and [`Prefs`] kept between sessions.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use kontra_library::{Cache, Catalog, Library, Prefs, Progress, Root, discover, index};

const WATCH: Duration = Duration::from_secs(30);
const KEEP: Duration = Duration::from_secs(10);
const FOLDER: &str = "kontra-v3";

fn nki(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nki"))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// What the scan thread does before the catalog scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Find {
    Nothing,
    Quick,
    Machine,
}

struct Scanned {
    catalog: Catalog,
    auto: Option<Vec<Root>>,
    found: Option<Vec<Root>>,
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
    pub summary: String,
    pub hint: Option<String>,
    pub problem: bool,
}

pub struct Browser {
    pub prefs: Prefs,
    pub catalog: Catalog,
    pub generation: u64,
    scan: Option<Running>,
    discovering: bool,
    quick_due: bool,
    auto: Vec<Root>,
    flatpak: Option<String>,
    prefs_path: Option<PathBuf>,
    cache_path: Option<PathBuf>,
    index_path: Option<PathBuf>,
    watch: (Option<mpsc::Receiver<bool>>, Instant),
    locating: Option<String>,
    paused: bool,
    kept: Instant,
    scans: u64,
    saved: Arc<Mutex<(u64, bool)>>,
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
    /// Opens prefs from `config` (falling back to v2's roots on first run) and starts a scan.
    #[must_use]
    pub fn open(config: Option<&Path>, cache: Option<&Path>) -> Self {
        let prefs_path = config.map(|c| c.join(FOLDER).join("prefs.json"));
        let prefs = prefs_path
            .as_deref()
            .and_then(read_json)
            .unwrap_or_else(|| Prefs {
                roots: config.map(v2_roots).unwrap_or_default(),
                ..Prefs::default()
            });
        let index_path = config.map(|c| c.join(FOLDER).join("library-index.json"));
        let libraries = index_path.as_deref().map(index::load).unwrap_or_default();
        let now = Instant::now();
        let mut browser = Self {
            prefs,
            catalog: Catalog {
                libraries,
                ..Catalog::default()
            },
            generation: 1,
            scan: None,
            discovering: false,
            quick_due: false,
            auto: Vec::new(),
            flatpak: discover::flatpak_app(),
            prefs_path,
            cache_path: cache.map(|c| c.join(FOLDER).join("bank-cache.json")),
            index_path,
            watch: (None, now),
            locating: None,
            paused: false,
            kept: now,
            scans: 0,
            saved: Arc::default(),
            notices: Vec::new(),
            user: None,
            on_ready: None,
        };
        browser.rescan();
        browser
    }

    pub fn set_on_ready(&mut self, ready: impl Fn() + Send + Sync + 'static) {
        self.on_ready = Some(Arc::new(ready));
    }

    pub fn discover(&mut self) {
        self.discovering = true;
        self.quick_due = true;
        self.rescan();
    }

    pub fn refresh(&mut self) {
        self.quick_due = self.discovering;
        self.rescan();
    }

    pub fn scan_machine(&mut self) {
        self.start(Find::Machine);
    }

    pub fn cancel(&mut self) {
        if let Some(running) = self.scan.take() {
            running.progress.stop();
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
            r.find == Find::Machine,
        ))
    }

    #[must_use]
    pub fn roots(&self) -> Vec<Root> {
        let mut auto = self.auto.clone();
        auto.extend(self.prefs.found.iter().cloned());
        discover::merge(&self.prefs.roots, &auto, &self.prefs.hidden)
    }

    #[must_use]
    pub fn folders(&self) -> Vec<FolderStatus> {
        self.roots()
            .into_iter()
            .map(|root| {
                let status = self.catalog.roots.iter().find(|s| s.path == root.path);
                FolderStatus {
                    summary: status
                        .map(kontra_library::RootStatus::summary)
                        .unwrap_or_default(),
                    hint: status.and_then(|s| s.hint(self.flatpak.as_deref())),
                    problem: status.is_some_and(|s| s.error.is_some() || s.libraries == 0),
                    auto: root.auto,
                    path: root.path,
                }
            })
            .collect()
    }

    pub fn rescan(&mut self) {
        let find = if std::mem::take(&mut self.quick_due) {
            Find::Quick
        } else {
            Find::Nothing
        };
        self.start(find);
    }

    fn start(&mut self, find: Find) {
        if let Some(running) = self.scan.take() {
            running.progress.stop();
        }
        let progress = Arc::new(Progress::default());
        progress.pause(self.paused);
        let (send, receive) = mpsc::channel();
        let (user, known, hidden, found) = (
            self.prefs.roots.clone(),
            self.auto.clone(),
            self.prefs.hidden.clone(),
            self.prefs.found.clone(),
        );
        let (cache_path, index_path) = (self.cache_path.clone(), self.index_path.clone());
        let mut previous = self.catalog.libraries.clone();
        let (scanning, on_ready) = (Arc::clone(&progress), self.on_ready.clone());
        self.scans += 1;
        let (scan, saved) = (self.scans, Arc::clone(&self.saved));
        let spawned = std::thread::Builder::new()
            .name("kontra-scan".into())
            .spawn(move || {
                let _turn = index_path.as_deref().and_then(turn);
                if scanning.cancel.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(saved) = index_path.as_deref().map(index::load)
                    && !saved.is_empty()
                {
                    previous = saved;
                }
                let (mut auto, mut found_now, mut all) = (None, None, known);
                match find {
                    Find::Nothing => all.extend(found),
                    Find::Quick => {
                        let quick = discover::quick(&scanning);
                        all = quick.clone();
                        all.extend(found);
                        auto = Some(quick);
                    }
                    Find::Machine => {
                        let machine = discover::machine(&scanning);
                        if scanning.cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        all.extend(machine.iter().cloned());
                        found_now = Some(machine);
                    }
                }
                scanning.folders.store(0, Ordering::Relaxed);
                scanning.found.store(0, Ordering::Relaxed);
                let roots = discover::merge(&user, &all, &hidden);
                let mut cache = cache_path.as_deref().map(Cache::load).unwrap_or_default();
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
                let moved = index::reconcile(&previous, &mut catalog, &roots);
                if let Some(path) = &cache_path {
                    let _ = path.parent().map(std::fs::create_dir_all);
                    let _ = cache.save(path);
                }
                if let Some(path) = &index_path {
                    save_index(&saved, (scan, true), path, &catalog.libraries);
                }
                let _ = send.send(Scanned {
                    catalog,
                    auto,
                    found: found_now,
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
        self.watch_disk();
        let Some(running) = self.scan.as_ref() else {
            return false;
        };
        let Ok(scanned) = running.result.try_recv() else {
            let partial = running.progress.take_partial();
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
            self.generation += u64::from(!partial.is_empty());
            return !partial.is_empty();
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
        if let Some(auto) = scanned.auto {
            self.auto = auto;
        }
        if let Some(found) = scanned.found {
            self.prefs.found = found;
            self.changed();
        }
        let mut catalog = scanned.catalog;
        self.with_user(&mut catalog);
        if catalog == self.catalog {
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
            .spawn(move || save_index(&saved, (scan, false), &path, &libraries));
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
            if let Some(kontakt) = &kontakt {
                let instruments = l.presets.iter().filter(|p| nki(p)).map(PathBuf::as_path);
                l.presets
                    .extend(kontra_library::presets::snapshots(kontakt, instruments));
            }
        }
    }

    #[must_use]
    pub fn kontakt(&self) -> Option<PathBuf> {
        self.prefs.kontakt_snapshots.clone().or_else(|| {
            self.user
                .as_ref()
                .and_then(|_| kontra_library::presets::kontakt_folder())
        })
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
        self.scan.is_some()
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
        self.prefs.starred.iter_mut().for_each(follow);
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
        if self.roots().iter().any(|r| folder.starts_with(&r.path)) {
            self.rescan();
        } else {
            self.push_root(folder, single);
        }
    }

    fn push_root(&mut self, path: PathBuf, single: bool) {
        self.prefs.hidden.retain(|h| *h != path);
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
        if self.scan.is_some() || self.watch.0.is_some() || self.watch.1.elapsed() < WATCH {
            return;
        }
        self.watch.1 = Instant::now();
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
            roots: self.catalog.roots.clone(),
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
        if root.auto {
            self.prefs.found.retain(|r| r.path != root.path);
            self.prefs.hidden.push(root.path);
        } else {
            self.prefs.roots.retain(|r| r.path != root.path);
        }
        self.changed();
        self.rescan();
    }

    pub fn set_kontakt(&mut self, folder: PathBuf) {
        self.prefs.kontakt_snapshots = Some(folder);
        self.changed();
        self.user_changed();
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

    pub fn set_theme(&self, tokens: &BTreeMap<String, String>) {
        if let Some(path) = self.theme_path() {
            save(&path, tokens);
        }
    }

    fn theme_path(&self) -> Option<PathBuf> {
        Some(self.prefs_path.as_ref()?.with_file_name("theme.json"))
    }

    fn changed(&mut self) {
        self.generation += 1;
        if let Some(path) = &self.prefs_path {
            save(path, &self.prefs);
        }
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
    kontra_format_uvi::inspect_programs(b)
        .map(|(presets, protection)| kontra_library::BankListing {
            presets,
            protection,
        })
        .map_err(|e| match e.protection() {
            Some(status) => kontra_library::BankError::protected(status.clone()),
            None => kontra_library::BankError::failed(e.to_string()),
        })
}

fn save(path: &Path, value: &impl serde::Serialize) {
    use std::sync::atomic::AtomicU64;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let Ok(json) = serde_json::to_vec_pretty(value) else {
        return;
    };
    let _ = path.parent().map(std::fs::create_dir_all);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("prefs.json");
    let tmp = path.with_file_name(format!("{file_name}.tmp.{}.{seq}", std::process::id()));
    let ok = std::fs::write(&tmp, json)
        .and_then(|()| replace_file(&tmp, path))
        .is_ok();
    if !ok {
        let _ = std::fs::remove_file(&tmp);
    }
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

fn save_index(saved: &Mutex<(u64, bool)>, at: (u64, bool), path: &Path, libraries: &[Library]) {
    let mut last = saved.lock().unwrap_or_else(PoisonError::into_inner);
    if at >= *last {
        let _ = index::save(path, libraries);
        *last = at;
    }
}

fn turn(index: &Path) -> Option<std::fs::File> {
    let path = index.with_file_name("scan.lock");
    let _ = path.parent().map(std::fs::create_dir_all);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .ok()?;
    file.lock().ok()?;
    Some(file)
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
        let again = Browser::open(Some(&dir), None);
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

    /// A root a machine scan found is listed as auto with how its scan went;
    /// removing it hides it for good, and adding it back unhides it.
    #[test]
    fn auto_roots_show_their_status_and_removing_one_hides_it() {
        let dir = std::env::temp_dir().join(format!("kontra-browser-auto-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let prefs = dir.join(FOLDER);
        std::fs::create_dir_all(&prefs).unwrap();
        let gone = dir.join("unmounted");
        let json = serde_json::json!({ "found": [{ "path": gone }] });
        std::fs::write(prefs.join("prefs.json"), json.to_string()).unwrap();
        let mut b = Browser::open(Some(&dir), None);
        for _ in 0..5000 {
            if !b.poll() && !b.scanning() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let folders = b.folders();
        assert_eq!(folders.len(), 1);
        assert!(folders[0].auto && folders[0].problem);
        assert_eq!(folders[0].summary, "not found");
        b.remove_root(0);
        let again = Browser::open(Some(&dir), None);
        assert!(again.roots().is_empty(), "a hidden auto root stays hidden");
        assert_eq!(again.prefs.hidden, std::slice::from_ref(&gone));
        b.add_root(gone.clone());
        assert!(b.prefs.hidden.is_empty(), "adding a folder unhides it");
        assert!(!b.roots()[0].auto);
        // The browsers' background index writes can still be landing in the
        // temp dir; cleanup is best effort, not what this test checks.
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
        let landed = || index::load(&path).remove(0).name;
        save_index(&saved, (1, true), &path, &named("Final"));
        save_index(&saved, (1, false), &path, &named("Partial"));
        assert_eq!(landed(), "Final");
        save_index(&saved, (2, false), &path, &named("Next"));
        assert_eq!(landed(), "Next");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One scan at a time holds the scan lock; another handle (another
    /// instance or process) waits until it is let go.
    #[test]
    fn one_scan_holds_the_disk_at_a_time() {
        let dir = std::env::temp_dir().join(format!("kontra-turn-{}", std::process::id()));
        let index = dir.join("library-index.json");
        let held = turn(&index).expect("the lock");
        let other = std::fs::File::open(dir.join("scan.lock")).unwrap();
        assert!(other.try_lock().is_err(), "a second scan waits");
        drop(held);
        assert!(other.try_lock().is_ok(), "its turn once the first ends");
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
}
