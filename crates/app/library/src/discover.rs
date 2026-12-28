//! Finding library folders the player never named: NI/UVI registrations,
//! Service Center XMLs, plists, Wine prefixes, UVI prefs, and parallel
//! extension-only machine walks. Every function here touches the disk and
//! must run on the scan thread.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Instant;

#[cfg(feature = "compat")]
use crate::{AUDIO, BANKS, MONOLITHS, is_preset_ext, unescape_xml};
use crate::{CORE_AUDIO, CORE_BANKS, CORE_PRESETS, Progress, Root, lock};

// ---------------------------------------------------------------------------
// The parallel walk.

/// Runs `visit` on every task starting from `starts` across `threads` threads
/// (LIFO depth-first). Ends when no task is left and no thread is busy.
pub(crate) fn par_walk<T: Send>(
    starts: Vec<T>,
    threads: usize,
    visit: impl Fn(T) -> Vec<T> + Sync,
) {
    struct Queue<T> {
        work: Vec<T>,
        busy: usize,
    }
    let queue = Mutex::new(Queue {
        work: starts,
        busy: 0,
    });
    let wake = Condvar::new();
    std::thread::scope(|s| {
        for _ in 0..threads.max(1) {
            s.spawn(|| {
                loop {
                    let task = {
                        let mut q = lock(&queue);
                        loop {
                            if let Some(task) = q.work.pop() {
                                q.busy += 1;
                                break task;
                            }
                            if q.busy == 0 {
                                wake.notify_all();
                                return;
                            }
                            q = wake.wait(q).unwrap_or_else(PoisonError::into_inner);
                        }
                    };
                    let more = visit(task);
                    let mut q = lock(&queue);
                    q.busy -= 1;
                    let any = !more.is_empty();
                    q.work.extend(more);
                    if any || q.busy == 0 {
                        wake.notify_all();
                    }
                }
            });
        }
    });
}

/// How many threads a walk uses. Disks rarely gain much past 8.
#[must_use]
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().min(8))
}

// ---------------------------------------------------------------------------
// The machine scan.

/// Limits on a machine walk. `Default` means no limit.
#[derive(Clone, Copy, Debug, Default)]
pub struct Limits {
    pub depth: Option<usize>,
    pub deadline: Option<Instant>,
    pub folders: Option<usize>,
}

/// A library folder that the walk matched.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hit {
    pub dir: PathBuf,
    /// Strongly marked (`.nicnt`, `Instruments`/`Multis`, presets + `Samples`/monolith) or holds banks.
    pub standalone: bool,
}

/// Folder names that never hold libraries, at any depth (lowercase).
const JUNK: &[&str] = &[
    "node_modules",
    "__pycache__",
    "$recycle.bin",
    "system volume information",
    "windows",
    "programdata",
    "appdata",
    "caches",
    "cache",
    "containers",
    "group containers",
    "developer",
    "lost+found",
    "samples",
    "proc",
    "steamapps",
    "tmp",
    "temp",
];

/// System folders a machine walk skips (starts themselves are always walked).
const SYSTEM: &[&str] = &[
    "/proc",
    "/sys",
    "/dev",
    "/run",
    "/usr",
    "/nix",
    "/gnu",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/etc",
    "/boot",
    "/efi",
    "/var",
    "/tmp",
    "/snap",
    "/System",
    "/private",
    "/cores",
    "/Applications",
];

/// Returns `true` when `path` is `/`, an OS system directory, the OS temp
/// directory (raw or canonicalized), or any directory named `tmp`/`temp`.
#[must_use]
pub fn is_excluded_system_or_temp(path: &Path) -> bool {
    if path == Path::new("/") {
        return true;
    }
    if SYSTEM.iter().any(|s| path == Path::new(s)) {
        return true;
    }
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| matches!(n.to_ascii_lowercase().as_str(), "tmp" | "temp"))
    {
        return true;
    }
    let temp = std::env::temp_dir();
    if path == temp {
        return true;
    }
    let temp_id = crate::path_identity(&temp);
    let path_id = crate::path_identity(path);
    if path_id == temp_id {
        return true;
    }
    SYSTEM.iter().any(|s| path_id == Path::new(s))
}

#[cfg(feature = "compat")]
fn ext_of(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Inside a `Program Files` folder, only NI's and UVI's folders are walked.
#[cfg(feature = "compat")]
fn program_files_child(parent: &Path, name: &str) -> bool {
    let is_pf = parent.file_name().is_some_and(|n| {
        n.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("program files")
    });
    !is_pf || name.contains("native instruments") || name.contains("uvi")
}

/// Every library folder under `starts`, without following symlinked folders.
#[cfg(feature = "compat")]
#[must_use]
pub fn walk(starts: &[PathBuf], limits: Limits, progress: &Progress) -> Vec<Hit> {
    let seen = Mutex::new(HashSet::<PathBuf>::new());
    // A non-symlink Unix directory keeps its basename when its ancestors
    // are canonicalized. Only possible exclusion matches need realpath.
    #[cfg(unix)]
    let temp_id = crate::path_identity(&std::env::temp_dir());
    let excluded_child = |path: &Path| {
        #[cfg(unix)]
        if let Some(name) = path.file_name()
            && Some(name) != temp_id.file_name()
            && !SYSTEM
                .iter()
                .any(|dir| dir.strip_prefix('/').is_some_and(|s| name == s))
        {
            return false;
        }
        is_excluded_system_or_temp(path)
    };
    let hits = Mutex::new(Vec::new());
    let over = || {
        progress.canceled()
            || limits.deadline.is_some_and(|d| Instant::now() >= d)
            || limits
                .folders
                .is_some_and(|n| progress.folders.load(Ordering::Relaxed) >= n)
    };
    let tasks: Vec<(PathBuf, usize)> = starts
        .iter()
        .filter(|s| !is_excluded_system_or_temp(s))
        .map(|s| (s.clone(), 0))
        .collect();
    par_walk(tasks, threads(), |(dir, depth)| {
        if over() || !lock(&seen).insert(dir.clone()) {
            return Vec::new();
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Vec::new();
        };
        progress.folders.fetch_add(1, Ordering::Relaxed);
        let (mut nicnt, mut instruments, mut samples, mut monolith) = (false, false, false, false);
        let (mut sdx_name, mut sdx_sounds, mut ample_dbconfig, mut ample_ascf) =
            (false, false, false, false);
        let (mut presets, mut banks, mut audio) = (0usize, 0usize, 0usize);
        let mut folders = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if kind.is_dir() {
                match name.as_str() {
                    "instruments" | "multis" => instruments = true,
                    "samples" => samples = true,
                    "sounds" => sdx_sounds = true,
                    _ => {}
                }
                let path = entry.path();
                if !JUNK.contains(&name.as_str())
                    && !excluded_child(&path)
                    && program_files_child(&dir, &name)
                {
                    folders.push(path);
                }
                continue;
            }
            if name == "name" {
                sdx_name = true;
            } else if name.starts_with("stackpack") {
                sdx_sounds = true;
            } else if name == "drumkit.xml" {
                presets += 1;
                continue;
            } else if name.ends_with("_dbconfig.cf") {
                ample_dbconfig = true;
                presets += 1;
                continue;
            }
            match name.rsplit_once('.').map_or("", |(_, ext)| ext) {
                "nicnt" => nicnt = true,
                "ascf" => ample_ascf = true,
                e if MONOLITHS.contains(&e) => monolith = true,
                "pak" if crate::unsupported_pack(&entry.path()) => banks += 1,
                e if BANKS.contains(&e) => banks += 1,
                e if is_preset_ext(e) => presets += 1,
                e if AUDIO.contains(&e) => audio += 1,
                _ => {}
            }
        }
        let sdx = sdx_name && sdx_sounds && crate::toontrack_title(&dir).is_some();
        let strong =
            nicnt || sdx || ample_dbconfig || instruments || (presets > 0 && (samples || monolith));
        if strong || presets > 0 || banks > 0 || ample_ascf {
            progress.found.fetch_add(1, Ordering::Relaxed);
            lock(&hits).push(Hit {
                dir: dir.clone(),
                standalone: strong || banks > 0 || ample_ascf,
            });
            if strong {
                return Vec::new();
            }
        }
        if audio >= crate::SAMPLE_ONLY || limits.depth.is_some_and(|d| depth >= d) {
            return Vec::new();
        }
        folders.sort();
        folders.into_iter().rev().map(|f| (f, depth + 1)).collect()
    });
    let mut hits = hits.into_inner().unwrap_or_else(PoisonError::into_inner);
    hits.sort();
    hits
}

fn finalize_roots(mut roots: Vec<Root>) -> Vec<Root> {
    roots.sort_by(|a, b| a.path.cmp(&b.path));
    roots.dedup_by(|a, b| a.path == b.path);
    nest(roots, &[])
}

/// The roots to scan for `hits`, grouping siblings and dropping nested roots.
#[must_use]
pub fn group(hits: &[Hit], starts: &[PathBuf]) -> Vec<Root> {
    let roots = hits
        .iter()
        .filter(|hit| !starts.contains(&hit.dir) && !is_excluded_system_or_temp(&hit.dir))
        .map(|hit| match hit.dir.parent() {
            Some(parent)
                if !starts.iter().any(|s| s == parent) && !is_excluded_system_or_temp(parent) =>
            {
                Root {
                    path: parent.to_path_buf(),
                    single: false,
                    auto: true,
                }
            }
            _ => Root {
                path: hit.dir.clone(),
                single: !hit.standalone,
                auto: true,
            },
        })
        .collect();
    finalize_roots(roots)
}

/// `roots` without those already covered by `others` or another of `roots`.
#[must_use]
pub fn nest(roots: Vec<Root>, others: &[Root]) -> Vec<Root> {
    let other_ids: Vec<(bool, PathBuf)> = others
        .iter()
        .map(|o| (o.single, crate::path_identity(&o.path)))
        .collect();
    let root_ids: Vec<(bool, PathBuf)> = roots
        .iter()
        .map(|r| (r.single, crate::path_identity(&r.path)))
        .collect();
    let covers =
        |(single, base): &(bool, PathBuf), p: &Path| !single && p != base && p.starts_with(base);
    roots
        .into_iter()
        .zip(&root_ids)
        .filter(|(_, (_, id))| {
            !other_ids.iter().any(|o| o.1 == *id || covers(o, id))
                && !root_ids.iter().any(|o| covers(o, id))
        })
        .map(|(r, _)| r)
        .collect()
}

fn dedup_dirs(out: &mut Vec<PathBuf>) {
    let mut seen = BTreeSet::new();
    out.retain(|p| p.is_dir() && seen.insert(p.clone()));
}

/// Where a machine scan starts: the home folder and every mounted volume.
#[must_use]
pub fn starts() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = dirs::home_dir().into_iter().collect();
    if cfg!(target_os = "linux") {
        if let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") {
            out.extend(
                mount_points(&mounts)
                    .into_iter()
                    .filter(|mp| mp != Path::new("/") && !is_excluded_system_or_temp(mp)),
            );
        }
        let user = std::env::var("USER").unwrap_or_default();
        for parent in [
            "/mnt".to_owned(),
            "/media".to_owned(),
            format!("/media/{user}"),
            format!("/run/media/{user}"),
        ] {
            out.extend(children(Path::new(&parent)));
        }
    } else if cfg!(target_os = "macos") {
        out.extend([
            PathBuf::from("/Users/Shared"),
            PathBuf::from("/Library/Application Support"),
        ]);
        out.extend(children(Path::new("/Volumes")));
    } else if cfg!(windows) {
        out.extend((b'A'..=b'Z').map(|l| PathBuf::from(format!("{}:\\", l as char))));
    }
    dedup_dirs(&mut out);
    out
}

fn children(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|e| {
            e.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default()
}

/// The mount points in `/proc/self/mounts` text that hold disk filesystems.
#[must_use]
pub fn mount_points(mounts: &str) -> Vec<PathBuf> {
    const DISK: &[&str] = &[
        "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "zfs", "ntfs", "ntfs3", "fuseblk", "exfat",
        "vfat", "hfsplus",
    ];
    mounts
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let (_dev, at, fs) = (f.next()?, f.next()?, f.next()?);
            let at = at.replace("\\040", " ");
            let system = at.starts_with("/boot")
                || at.starts_with("/efi")
                || (SYSTEM
                    .iter()
                    .any(|s| at == *s || at.starts_with(&format!("{s}/")))
                    && !at.starts_with("/run/media"));
            (DISK.contains(&fs) && !system).then(|| PathBuf::from(at))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Registrations and default folders (third-party compat only).

#[cfg(feature = "compat")]
mod compat_registrations {
    use super::{BTreeSet, Path, PathBuf, children, dedup_dirs, unescape_xml};

    /// Folders that Native Instruments and UVI registered or install to by default.
    #[must_use]
    pub fn registered() -> Vec<PathBuf> {
        let home = dirs::home_dir().unwrap_or_default();
        let mut out = Vec::new();
        #[cfg(windows)]
        {
            for hive in ["HKLM", "HKCU"] {
                let key = format!(r"{hive}\SOFTWARE\Native Instruments");
                if let Some(text) = run("reg", &["query", &key, "/s", "/v", "ContentDir"]) {
                    out.extend(reg_query(&text).into_iter().map(PathBuf::from));
                }
                for (sub, val) in [
                    (r"SOFTWARE\com.uvisoundsource", "SoundBanksFolders"),
                    (r"SOFTWARE\UVI", "SoundBanksFolders"),
                    (r"SOFTWARE\UVI", "SoundBankPath"),
                ] {
                    let uvi_key = format!(r"{hive}\{sub}");
                    if let Some(text) = run("reg", &["query", &uvi_key, "/s", "/v", val]) {
                        out.extend(uvi_soundbank_folders(&text).into_iter().map(PathBuf::from));
                        out.extend(reg_query_value(&text, val).into_iter().map(PathBuf::from));
                    }
                }
            }
            let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
            for common in [env("CommonProgramFiles"), env("CommonProgramFiles(x86)")]
                .into_iter()
                .flatten()
            {
                out.extend(
                    xml_dirs(&common.join(r"Native Instruments\Service Center"))
                        .into_iter()
                        .map(PathBuf::from),
                );
            }
            let public = env("PUBLIC").unwrap_or_else(|| r"C:\Users\Public".into());
            let program = env("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
            let program_data = env("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
            out.extend([
                public.join(r"Documents\Native Instruments"),
                public.join(r"Documents\UVISoundBanks"),
                public.join(r"Documents\UVI Soundbanks"),
                program.join("Native Instruments"),
                program.join("UVISoundBanks"),
                program.join("UVI Soundbanks"),
                program.join(r"UVI\Soundbanks"),
                program_data.join("UVISoundBanks"),
                program_data.join("UVI Soundbanks"),
                program_data.join("Toontrack"),
                home.join(r"Documents\Native Instruments"),
                home.join(r"Documents\UVISoundBanks"),
                home.join(r"Documents\UVI Soundbanks"),
                home.join(r"Documents\Toontrack"),
            ]);
            if let Some(docs) = dirs::document_dir() {
                out.extend([
                    docs.join("Native Instruments"),
                    docs.join("UVISoundBanks"),
                    docs.join("UVI Soundbanks"),
                    docs.join("Toontrack"),
                ]);
            }
            for base in [env("APPDATA"), env("LOCALAPPDATA"), Some(program_data)]
                .into_iter()
                .flatten()
            {
                for sub in ["UVI", "UVIWorkstation", "UVI Portal"] {
                    out.extend(uvi_pref_dirs(&base.join(sub), None));
                }
            }
        }
        #[cfg(target_os = "macos")]
        {
            let sc = Path::new("/Library/Application Support/Native Instruments/Service Center");
            out.extend(xml_dirs(sc).iter().flat_map(|d| hfs_path(d)));
            for prefs in [
                PathBuf::from("/Library/Preferences"),
                home.join("Library/Preferences"),
            ] {
                for plist in files(&prefs, |n| {
                    n.starts_with("com.native-instruments.") && n.ends_with(".plist")
                }) {
                    let path = plist.to_string_lossy().into_owned();
                    if let Some(xml) = run("plutil", &["-convert", "xml1", "-o", "-", &path]) {
                        out.extend(plist_dirs(&xml).iter().flat_map(|d| hfs_path(d)));
                    }
                }
                for plist in files(&prefs, |n| {
                    (n.starts_with("com.uvisoundsource.") || n.starts_with("com.uvi."))
                        && n.ends_with(".plist")
                }) {
                    let path = plist.to_string_lossy().into_owned();
                    if let Some(xml) = run("plutil", &["-convert", "xml1", "-o", "-", &path]) {
                        out.extend(
                            uvi_soundbank_folders(&xml)
                                .into_iter()
                                .flat_map(|d| hfs_path(&d)),
                        );
                    }
                }
            }
            out.extend([
                PathBuf::from("/Users/Shared"),
                "/Library/Application Support/Native Instruments".into(),
                "/Library/Application Support/UVISoundBanks".into(),
                "/Library/Application Support/UVI Soundbanks".into(),
                "/Library/Application Support/Toontrack".into(),
                home.join("Library/Application Support/UVISoundBanks"),
                home.join("Library/Application Support/UVI Soundbanks"),
                home.join("Documents/Toontrack"),
                home.join("Documents/Native Instruments"),
                home.join("Documents/UVISoundBanks"),
                home.join("Documents/UVI Soundbanks"),
                home.join("Music/UVISoundBanks"),
                home.join("Music/UVI Soundbanks"),
            ]);
            for base in [
                home.join("Library/Application Support"),
                PathBuf::from("/Library/Application Support"),
            ] {
                for sub in ["UVI", "UVIWorkstation", "UVI Portal"] {
                    out.extend(uvi_pref_dirs(&base.join(sub), None));
                }
            }
            out.extend(uvi_pref_dirs(&home.join("Library/Preferences"), None));
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            out.extend([
                home.join("Documents/Native Instruments"),
                home.join("Documents/UVISoundBanks"),
                home.join("Documents/UVI Soundbanks"),
                home.join("UVI Soundbanks"),
                home.join("UVISoundBanks"),
                home.join("Music/UVISoundBanks"),
                home.join("Music/UVI Soundbanks"),
                home.join("Documents/Toontrack"),
            ]);
            if let Some(docs) = dirs::document_dir() {
                out.extend([docs.join("UVISoundBanks"), docs.join("UVI Soundbanks")]);
            }
            for prefix in wine_prefixes(&home) {
                out.extend(in_prefix(&prefix));
            }
        }
        dedup_dirs(&mut out);
        out
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn run(program: &str, args: &[&str]) -> Option<String> {
        let mut cmd = std::process::Command::new(program);
        cmd.args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd.output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// The files directly in `dir` whose lowercase name passes `keep`.
    fn files(dir: &Path, keep: impl Fn(&str) -> bool) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|e| {
                e.flatten()
                    .filter(|e| keep(&e.file_name().to_string_lossy().to_lowercase()))
                    .map(|e| e.path())
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }

    /// The `ContentDir` values of every Service Center XML in `dir`.
    fn xml_dirs(dir: &Path) -> Vec<String> {
        files(dir, |n| n.ends_with(".xml"))
            .iter()
            .filter_map(|f| std::fs::read(f).ok())
            .flat_map(|b| service_center_xml(&String::from_utf8_lossy(&b)))
            .collect()
    }

    /// Wine prefixes under `home` that contain a `system.reg`.
    #[cfg(all(unix, not(target_os = "macos")))]
    fn wine_prefixes(home: &Path) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = std::env::var_os("WINEPREFIX")
            .map(PathBuf::from)
            .into_iter()
            .collect();
        out.push(home.join(".wine"));
        for parent in [
            ".local/share/wineprefixes",
            ".local/share/bottles/bottles",
            ".var/app/com.usebottles.bottles/data/bottles/bottles",
            "Games",
        ] {
            for dir in children(&home.join(parent)) {
                out.push(dir.join("prefix"));
                out.push(dir);
            }
        }
        let mut seen = BTreeSet::new();
        out.retain(|p| p.join("system.reg").is_file() && seen.insert(p.clone()));
        out
    }

    /// The NI and UVI folders that a Wine prefix registered or holds, as host paths.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[must_use]
    pub fn in_prefix(prefix: &Path) -> Vec<PathBuf> {
        let mut wins = Vec::new();
        for reg in ["system.reg", "user.reg"] {
            if let Ok(b) = std::fs::read(prefix.join(reg)) {
                let text = String::from_utf8_lossy(&b);
                wins.extend(reg_file(&text));
                wins.extend(uvi_reg_file(&text));
                wins.extend(toontrack_reg_file(&text));
            }
        }
        let c = prefix.join("drive_c");
        for pf in ["Program Files", "Program Files (x86)"] {
            wins.extend(xml_dirs(
                &c.join(pf)
                    .join("Common Files/Native Instruments/Service Center"),
            ));
        }
        let mut out: Vec<PathBuf> = wins.iter().map(|w| wine_path(prefix, w)).collect();
        out.extend([
            c.join("users/Public/Documents/Native Instruments"),
            c.join("users/Public/Documents/UVISoundBanks"),
            c.join("users/Public/Documents/UVI Soundbanks"),
            c.join("Program Files/Native Instruments"),
            c.join("Program Files/UVISoundBanks"),
            c.join("Program Files/UVI Soundbanks"),
            c.join("ProgramData/UVISoundBanks"),
            c.join("ProgramData/UVI Soundbanks"),
            c.join("ProgramData/Toontrack"),
        ]);
        out.extend(uvi_pref_dirs(&c.join("ProgramData/UVI"), Some(prefix)));
        for user in children(&c.join("users")) {
            out.push(user.join("Documents/Native Instruments"));
            out.push(user.join("Documents/UVISoundBanks"));
            out.push(user.join("Documents/UVI Soundbanks"));
            for sub in [
                "AppData/Roaming/UVI",
                "AppData/Roaming/UVIWorkstation",
                "AppData/Roaming/UVI Portal",
                "AppData/Local/UVI",
                "AppData/Local/UVIWorkstation",
            ] {
                out.extend(uvi_pref_dirs(&user.join(sub), Some(prefix)));
            }
        }
        out.retain(|p| p.is_dir());
        out
    }

    /// Decodes UTF-8 or UTF-16LE/BE (BOM-prefixed) preference/settings file bytes.
    fn decode_text(bytes: &[u8]) -> String {
        if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
            let words: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            return String::from_utf16_lossy(&words);
        }
        if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
            let words: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_be_bytes)
                .collect();
            return String::from_utf16_lossy(&words);
        }
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        String::from_utf8_lossy(bytes).into_owned()
    }

    fn is_uvi_pref_dir(dir: &Path) -> bool {
        dir.file_name().is_some_and(|n| {
            let lower = n.to_string_lossy().to_ascii_lowercase();
            lower == "uvi" || lower.contains("uvi") || lower.contains("falcon")
        })
    }

    fn has_ufs_within(dir: &Path, depth: usize) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with('.') {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_file() && name.ends_with(".ufs") {
                return true;
            }
            if meta.is_dir() && depth > 0 {
                subdirs.push(entry.path());
            }
        }
        depth > 0
            && subdirs
                .into_iter()
                .take(64)
                .any(|d| has_ufs_within(&d, depth - 1))
    }

    /// Soundbank folders scraped from UVI Workstation/Falcon preference files.
    fn uvi_pref_dirs(dir: &Path, prefix: Option<&Path>) -> Vec<PathBuf> {
        let mut texts = Vec::new();
        let in_uvi_dir = is_uvi_pref_dir(dir);
        let mut stack = vec![(dir.to_path_buf(), 0)];
        while let Some((d, depth)) = stack.pop() {
            for entry in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let path = entry.path();
                let Ok(meta) = entry.metadata() else { continue };
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if meta.is_dir() && depth < 3 {
                    stack.push((path, depth + 1));
                } else if meta.is_file()
                    && meta.len() < 2 * 1024 * 1024
                    && (in_uvi_dir || name.contains("uvi") || name.contains("falcon"))
                {
                    let Ok(bytes) = std::fs::read(&path) else {
                        continue;
                    };
                    #[cfg(target_os = "macos")]
                    if bytes.starts_with(b"bplist")
                        && let Some(p) = path.to_str()
                        && let Some(xml) = run("plutil", &["-convert", "xml1", "-o", "-", p])
                    {
                        texts.push(xml);
                        continue;
                    }
                    texts.push(decode_text(&bytes));
                }
            }
        }
        let resolve = |raw: String| -> PathBuf {
            match prefix {
                Some(prefix) if !raw.starts_with('/') => wine_path(prefix, &raw),
                _ => PathBuf::from(raw),
            }
        };
        let mut out = Vec::new();
        for text in &texts {
            // Explicit UVI soundbank settings tags are trusted directly when the folder exists.
            for folder in uvi_soundbank_folders(text) {
                let path = resolve(folder);
                if path.is_dir() {
                    out.push(path);
                }
            }
            // Free-text fallback for non-standard configs: require soundbank naming or a `.ufs` bank nearby.
            let unescaped = unescape_xml_deep(text);
            for candidate in paths_in(&unescaped) {
                let path = resolve(candidate);
                let lower = path.to_string_lossy().to_lowercase();
                if path.is_dir() && (lower.contains("soundbank") || has_ufs_within(&path, 1)) {
                    out.push(path);
                }
            }
        }
        out
    }

    // ---------------------------------------------------------------------------
    // Parsers, pure and tested on fixture text.

    /// `ContentDir` values from `reg query … /s /v ContentDir` output.
    #[must_use]
    pub fn reg_query(text: &str) -> Vec<String> {
        reg_query_value(text, "ContentDir")
    }

    fn reg_query_value(text: &str, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        for l in text.lines() {
            let Some(rest) = l.trim().strip_prefix(name).map(str::trim_start) else {
                continue;
            };
            let Some(value) = rest
                .strip_prefix("REG_SZ")
                .or_else(|| rest.strip_prefix("REG_EXPAND_SZ"))
                .map(str::trim)
            else {
                continue;
            };
            if value.is_empty() || value.starts_with('<') {
                continue;
            }
            for part in value.split(';') {
                let trimmed = part.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_owned());
                }
            }
        }
        out
    }

    fn reg_section_values<'a>(text: &'a str, section: &str, prefix: &str) -> Vec<&'a str> {
        let mut active = false;
        let mut out = Vec::new();
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                active = line.to_ascii_lowercase().contains(section);
            } else if active && let Some(value) = line.strip_prefix(prefix) {
                out.push(value);
            }
        }
        out
    }

    /// `ContentDir` values in the Native Instruments keys of a Wine `.reg` file.
    #[must_use]
    pub fn reg_file(text: &str) -> Vec<String> {
        reg_section_values(text, "native instruments", "\"ContentDir\"=\"")
            .into_iter()
            .map(|v| v.strip_suffix('"').unwrap_or(v).replace("\\\\", "\\"))
            .collect()
    }

    /// UVI `SoundBanksFolders` paths under `com.uvisoundsource` in a Wine `.reg` file.
    #[must_use]
    pub fn uvi_reg_file(text: &str) -> Vec<String> {
        reg_section_values(text, "com.uvisoundsource", "\"SoundBanksFolders\"=")
            .into_iter()
            .flat_map(|v| uvi_soundbank_folders(&v.replace("\\\"", "\"").replace("\\\\", "\\")))
            .collect()
    }

    fn xml_extract(text: &str, open: &str, close: &str) -> Vec<String> {
        text.split(open)
            .skip(1)
            .filter_map(|s| s.split_once(close))
            .map(|(v, _)| unescape_xml(v.trim()))
            .filter(|v| !v.is_empty())
            .collect()
    }

    fn unescape_xml_deep(s: &str) -> String {
        let step = |input: &str| {
            unescape_xml(input)
                .replace("&#10;", "\n")
                .replace("&#13;", "\r")
                .replace("&#9;", "\t")
                .replace("&#34;", "\"")
                .replace("&#39;", "'")
                .replace("&#38;", "&")
        };
        let once = step(s);
        if once.contains("&lt;") || once.contains("&quot;") || once.contains("&amp;") {
            step(&once)
        } else {
            once
        }
    }

    fn extract_attr(tag_body: &str, attr: &str) -> Option<String> {
        let lower = tag_body.to_ascii_lowercase();
        let mut at = 0;
        while let Some(pos) = lower.get(at..)?.find(attr) {
            let start = at + pos;
            let boundary = start == 0
                || tag_body
                    .as_bytes()
                    .get(start - 1)
                    .is_some_and(|b| b.is_ascii_whitespace());
            let after = start + attr.len();
            if boundary
                && let Some(rest) = tag_body.get(after..)
                && let Some(after_eq) = rest.trim_start().strip_prefix('=')
            {
                let after_eq = after_eq.trim_start();
                let (quote, tail) = if let Some(t) = after_eq.strip_prefix('"') {
                    ('"', t)
                } else if let Some(t) = after_eq.strip_prefix('\'') {
                    ('\'', t)
                } else {
                    at = after;
                    continue;
                };
                let (val, _) = tail.split_once(quote)?;
                let cleaned = unescape_xml(val.trim());
                if !cleaned.is_empty() {
                    return Some(cleaned);
                }
            }
            at = after;
        }
        None
    }

    fn looks_like_dir_path(s: &str) -> bool {
        (s.starts_with('/') && s.len() > 1)
            || matches!(s.as_bytes(), [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic())
            || s.starts_with(r"\\")
    }

    /// Soundbank folder paths from UVI `SoundBanksFolders` registry values,
    /// `UVIWorkstation.settings` / `Falcon.settings` XML (including XML-escaped
    /// nested `<SearchPaths>`), or macOS XML plists.
    #[must_use]
    pub fn uvi_soundbank_folders(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut push = |raw: String| {
            for part in raw.split(';') {
                let trimmed = part.trim().trim_end_matches(['/', '\\']);
                // Keep drive roots like `C:` as `C:\`.
                let normalized = if matches!(trimmed.as_bytes(), [d, b':'] if d.is_ascii_alphabetic())
                {
                    format!("{trimmed}\\")
                } else {
                    trimmed.to_owned()
                };
                if !normalized.is_empty()
                    && looks_like_dir_path(&normalized)
                    && !out.contains(&normalized)
                {
                    out.push(normalized);
                }
            }
        };
        let expanded = unescape_xml_deep(text);
        for source in [text, expanded.as_str()] {
            // `<folder ... path="..." .../>` (any attribute order, single or double quotes)
            for chunk in source.split("<folder").skip(1) {
                if let Some((tag, _)) = chunk.split_once('>')
                    && let Some(path) = extract_attr(tag, "path")
                {
                    push(path);
                }
            }
            // `<Folder ... path="..."/>`
            for chunk in source.split("<Folder").skip(1) {
                if let Some((tag, _)) = chunk.split_once('>')
                    && let Some(path) = extract_attr(tag, "path")
                {
                    push(path);
                }
            }
            // `<SoundBankPath>...</SoundBankPath>`, `<SoundBanks>...</SoundBanks>`, `<Directory>...</Directory>`
            for (open, close) in [
                ("<SoundBankPath>", "</SoundBankPath>"),
                ("<SoundBanks>", "</SoundBanks>"),
                ("<SoundBank>", "</SoundBank>"),
                ("<Directory>", "</Directory>"),
            ] {
                for val in xml_extract(source, open, close) {
                    if looks_like_dir_path(&val) {
                        push(val);
                    }
                }
            }
            // JUCE `<VALUE name="SoundBanksFolders" val="..."/>` plain path / semicolon list
            for chunk in source.split("<VALUE").skip(1) {
                if let Some((tag, _)) = chunk.split_once('>')
                    && let Some(name) = extract_attr(tag, "name")
                    && name.to_ascii_lowercase().contains("soundbank")
                    && let Some(val) = extract_attr(tag, "val")
                    && !val.trim_start().starts_with('<')
                    && looks_like_dir_path(&val)
                {
                    push(val);
                }
            }
            // macOS plist `<key>SoundBanksFolders</key><string>…</string>` or `<array><string>…</string></array>`
            for chunk in source.split("<key>SoundBanksFolders</key>").skip(1) {
                let trimmed = chunk.trim_start();
                if let Some(rest) = trimmed.strip_prefix("<string>")
                    && let Some((val, _)) = rest.split_once("</string>")
                {
                    let val = unescape_xml(val.trim());
                    if !val.starts_with('<') && looks_like_dir_path(&val) {
                        push(val);
                    }
                } else if let Some(rest) = trimmed.strip_prefix("<array>")
                    && let Some((arr, _)) = rest.split_once("</array>")
                {
                    for val in xml_extract(arr, "<string>", "</string>") {
                        if looks_like_dir_path(&val) {
                            push(val);
                        }
                    }
                }
            }
        }
        out
    }

    /// Every `<ContentDir>` value in a Service Center XML.
    #[must_use]
    pub fn service_center_xml(text: &str) -> Vec<String> {
        xml_extract(text, "<ContentDir>", "</ContentDir>")
    }

    /// The `ContentDir` `<string>` values in an XML plist.
    #[must_use]
    pub fn plist_dirs(text: &str) -> Vec<String> {
        text.split("<key>ContentDir</key>")
            .skip(1)
            .filter_map(|s| {
                let s = s.trim_start().strip_prefix("<string>")?;
                Some(unescape_xml(s.split_once("</string>")?.0.trim()))
            })
            .collect()
    }

    /// A Mac path as NI writes it: POSIX as-is, or HFS as both `/Volumes/<vol>/…` and `/…`.
    #[must_use]
    pub fn hfs_path(s: &str) -> Vec<PathBuf> {
        if s.starts_with('/') || !s.contains(':') {
            return vec![PathBuf::from(s)];
        }
        let mut parts = s.split(':').filter(|p| !p.is_empty());
        let Some(volume) = parts.next() else {
            return Vec::new();
        };
        let rest: PathBuf = parts.collect();
        vec![
            Path::new("/Volumes").join(volume).join(&rest),
            Path::new("/").join(rest),
        ]
    }

    /// A Windows path inside Wine `prefix`, as a host path.
    #[must_use]
    pub fn wine_path(prefix: &Path, win: &str) -> PathBuf {
        let win = win.replace('\\', "/");
        let (drive, rest) = match win.as_bytes() {
            [d, b':', ..] if d.is_ascii_alphabetic() => (d.to_ascii_lowercase(), &win[2..]),
            _ => return PathBuf::from(win),
        };
        let rest = rest.trim_matches('/');
        let base = match drive {
            b'z' => PathBuf::from("/"),
            b'c' => prefix.join("drive_c"),
            d => prefix.join("dosdevices").join(format!("{}:", d as char)),
        };
        if rest.is_empty() {
            base
        } else {
            base.join(rest)
        }
    }

    /// Parses `<VALUE name="InstDir" val="..."/>` (and `<InstDir>...</InstDir>`)
    /// from Ample Sound `Configs/*_inst.xml` files.
    #[must_use]
    pub fn ample_inst_xml(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut push = |raw: String| {
            let trimmed = raw.trim().trim_end_matches(['/', '\\']);
            if !trimmed.is_empty() && !out.iter().any(|p| p == trimmed) {
                out.push(trimmed.to_owned());
            }
        };
        for chunk in text.split("<VALUE").skip(1) {
            if let Some((tag, _)) = chunk.split_once('>')
                && let Some(name) = extract_attr(tag, "name")
                && name.eq_ignore_ascii_case("instdir")
                && let Some(val) = extract_attr(tag, "val")
            {
                push(val);
            }
        }
        for val in xml_extract(text, "<InstDir>", "</InstDir>") {
            push(val);
        }
        out
    }

    /// Resolves a raw `InstDir` string to host path candidates, including Wine
    /// `Z:\...` and prefix drive letters on Unix.
    fn resolve_ample_inst_path(raw: &str, wine_prefixes: &[PathBuf]) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let direct = PathBuf::from(raw);
        if direct.is_dir() {
            out.push(direct);
            return out;
        }
        #[cfg(target_os = "macos")]
        {
            for p in hfs_path(raw) {
                if p.is_dir() {
                    out.push(p);
                }
            }
        }
        #[cfg(unix)]
        {
            let slash = raw.replace('\\', "/");
            if let [d, b':', ..] = slash.as_bytes()
                && d.eq_ignore_ascii_case(&b'z')
            {
                let rest = slash[2..].trim_matches('/');
                let mapped = if rest.is_empty() {
                    PathBuf::from("/")
                } else {
                    PathBuf::from("/").join(rest)
                };
                if mapped.is_dir() {
                    out.push(mapped);
                }
            }
            for prefix in wine_prefixes {
                let mapped = wine_path(prefix, raw);
                if mapped.is_dir() {
                    out.push(mapped);
                }
            }
        }
        #[cfg(not(unix))]
        let _ = wine_prefixes;
        out
    }

    fn has_ample_presets_within(dir: &Path, depth: usize) -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_file() {
                if name.ends_with("_dbconfig.cf")
                    || crate::is_ample_preset_ext(&super::ext_of(&name))
                {
                    return true;
                }
            } else if kind.is_dir() && depth > 0 {
                subdirs.push(entry.path());
            }
        }
        depth > 0
            && subdirs
                .into_iter()
                .take(128)
                .any(|d| has_ample_presets_within(&d, depth - 1))
    }

    /// Reads `<ample_root>/*/Configs/*_inst.xml` for `InstDir` sample library
    /// locations (resolving Wine `Z:\...` paths too) and includes `ample_root`
    /// itself when it holds `.a*state` / Ample presets.
    #[must_use]
    pub fn ample_inst_dirs_in(ample_root: &Path, wine_prefixes: &[PathBuf]) -> Vec<PathBuf> {
        let mut out = Vec::new();
        if !ample_root.is_dir() {
            return out;
        }
        for inst_dir in children(ample_root) {
            for sub in children(&inst_dir) {
                let is_configs = sub
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("configs"));
                if !is_configs {
                    continue;
                }
                for xml in files(&sub, |n| n.ends_with("_inst.xml")) {
                    if let Ok(bytes) = std::fs::read(&xml) {
                        let text = decode_text(&bytes);
                        for raw in ample_inst_xml(&text) {
                            out.extend(resolve_ample_inst_path(&raw, wine_prefixes));
                        }
                    }
                }
            }
        }
        if has_ample_presets_within(ample_root, 3) {
            out.push(ample_root.to_path_buf());
        }
        dedup_dirs(&mut out);
        out
    }

    /// Ample Sound library directories parsed from `Documents/Ample Sound/*/Configs/*_inst.xml`
    /// plus `Documents/Ample Sound` itself when it holds `.a*state` factory presets.
    #[must_use]
    pub fn ample_inst_dirs() -> Vec<PathBuf> {
        let home = dirs::home_dir().unwrap_or_default();
        let mut roots = vec![home.join("Documents/Ample Sound")];
        if let Some(docs) = dirs::document_dir() {
            roots.push(docs.join("Ample Sound"));
        }
        #[cfg(target_os = "macos")]
        {
            roots.push(PathBuf::from("/Users/Shared/Ample Sound"));
        }
        #[cfg(windows)]
        {
            let public = std::env::var_os("PUBLIC")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"));
            roots.push(public.join(r"Documents\Ample Sound"));
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        let prefixes = wine_prefixes(&home);
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let prefixes: Vec<PathBuf> = Vec::new();
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            for prefix in &prefixes {
                let c = prefix.join("drive_c");
                roots.push(c.join("users/Public/Documents/Ample Sound"));
                for user in children(&c.join("users")) {
                    roots.push(user.join("Documents/Ample Sound"));
                }
            }
        }
        dedup_dirs(&mut roots);
        let mut out = Vec::new();
        for root in roots {
            out.extend(ample_inst_dirs_in(&root, &prefixes));
        }
        dedup_dirs(&mut out);
        out
    }

    fn is_toontrack_path_key(key: &str) -> bool {
        let lower = key.to_ascii_lowercase();
        matches!(lower.as_str(), "homepath" | "soundpath" | "slpath" | "path")
            || lower.starts_with("sl_path_")
            || lower.starts_with("sl_pathb_")
    }

    /// Parses Toontrack path values (`HomePath`, `SoundPath`, `SLPath`, `Path`,
    /// `SL_Path_*`, `SL_PathB_*`) from Windows `reg query` output.
    #[must_use]
    pub fn toontrack_reg_query(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for l in text.lines() {
            let trimmed = l.trim();
            let Some((key, rest)) = trimmed.split_once(char::is_whitespace) else {
                continue;
            };
            if !is_toontrack_path_key(key) {
                continue;
            }
            let rest = rest.trim_start();
            let Some(value) = rest
                .strip_prefix("REG_SZ")
                .or_else(|| rest.strip_prefix("REG_EXPAND_SZ"))
                .map(str::trim)
            else {
                continue;
            };
            if value.is_empty() || value.starts_with('<') {
                continue;
            }
            for part in value.split(';') {
                let cleaned = part.trim();
                if looks_like_dir_path(cleaned) && !out.iter().any(|p| p == cleaned) {
                    out.push(cleaned.to_owned());
                }
            }
        }
        out
    }

    /// Parses Toontrack path values (`HomePath`, `SoundPath`, `SLPath`, `Path`,
    /// `SL_Path_*`, `SL_PathB_*`) from Wine `.reg` text (`Superior2` / `Superior3`
    /// / `EZDrummer` under `[Software\\...\\Toontrack\\...]`).
    #[must_use]
    pub fn toontrack_reg_file(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut active = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                active = line.to_ascii_lowercase().contains("toontrack");
                continue;
            }
            if !active {
                continue;
            }
            let Some(rest) = line.strip_prefix('"') else {
                continue;
            };
            let Some((key, after_key)) = rest.split_once("\"=\"") else {
                continue;
            };
            if !is_toontrack_path_key(key) {
                continue;
            }
            let cleaned = after_key
                .strip_suffix('"')
                .unwrap_or(after_key)
                .replace("\\\\", "\\");
            if looks_like_dir_path(&cleaned) && !out.contains(&cleaned) {
                out.push(cleaned);
            }
        }
        out
    }

    /// Parses Toontrack path values from a macOS XML plist.
    #[must_use]
    pub fn toontrack_plist_dirs(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for key in ["HomePath", "SoundPath", "SLPath", "Path", "Libraries"] {
            let tag = format!("<key>{key}</key>");
            for chunk in text.split(&tag).skip(1) {
                let trimmed = chunk.trim_start();
                if let Some(rest) = trimmed.strip_prefix("<string>")
                    && let Some((val, _)) = rest.split_once("</string>")
                {
                    let val = unescape_xml(val.trim());
                    if looks_like_dir_path(&val) && !out.contains(&val) {
                        out.push(val);
                    }
                } else if let Some(rest) = trimmed.strip_prefix("<array>")
                    && let Some((arr, _)) = rest.split_once("</array>")
                {
                    for val in xml_extract(arr, "<string>", "</string>") {
                        if looks_like_dir_path(&val) && !out.contains(&val) {
                            out.push(val);
                        }
                    }
                }
            }
        }
        out
    }

    /// Cross-platform Toontrack (Superior Drummer / EZdrummer) library paths
    /// from Windows/macOS/Wine registry, plists, ProgramData, and Documents.
    #[must_use]
    pub fn toontrack_paths() -> Vec<PathBuf> {
        let home = dirs::home_dir().unwrap_or_default();
        let mut out = Vec::new();
        #[cfg(windows)]
        {
            for hive in ["HKLM", "HKCU"] {
                let key = format!(r"{hive}\SOFTWARE\Toontrack");
                if let Some(text) = run("reg", &["query", &key, "/s"]) {
                    out.extend(toontrack_reg_query(&text).into_iter().map(PathBuf::from));
                }
            }
            let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
            let public = env("PUBLIC").unwrap_or_else(|| r"C:\Users\Public".into());
            let program = env("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into());
            let program_data = env("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into());
            out.extend([
                program_data.join("Toontrack"),
                program.join("Toontrack"),
                public.join(r"Documents\Toontrack"),
                home.join(r"Documents\Toontrack"),
            ]);
            if let Some(docs) = dirs::document_dir() {
                out.push(docs.join("Toontrack"));
            }
        }
        #[cfg(target_os = "macos")]
        {
            for prefs in [
                PathBuf::from("/Library/Preferences"),
                home.join("Library/Preferences"),
            ] {
                for plist in files(&prefs, |n| {
                    n.starts_with("com.toontrack.") && n.ends_with(".plist")
                }) {
                    let path = plist.to_string_lossy().into_owned();
                    if let Some(xml) = run("plutil", &["-convert", "xml1", "-o", "-", &path]) {
                        out.extend(
                            toontrack_plist_dirs(&xml)
                                .into_iter()
                                .flat_map(|d| hfs_path(&d)),
                        );
                    }
                }
            }
            out.extend([
                PathBuf::from("/Library/Application Support/Toontrack"),
                PathBuf::from("/Library/Application Support/EZDrummer"),
                PathBuf::from("/Library/Application Support/Superior Drummer 3"),
                PathBuf::from("/Users/Shared/Toontrack"),
                home.join("Library/Application Support/Toontrack"),
                home.join("Documents/Toontrack"),
            ]);
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            out.extend([
                home.join("Documents/Toontrack"),
                home.join("Music/Toontrack"),
            ]);
            if let Some(docs) = dirs::document_dir() {
                out.push(docs.join("Toontrack"));
            }
            for prefix in wine_prefixes(&home) {
                for reg in ["system.reg", "user.reg"] {
                    if let Ok(b) = std::fs::read(prefix.join(reg)) {
                        let text = String::from_utf8_lossy(&b);
                        for raw in toontrack_reg_file(&text) {
                            out.push(wine_path(&prefix, &raw));
                        }
                    }
                }
                let c = prefix.join("drive_c");
                out.extend([
                    c.join("ProgramData/Toontrack"),
                    c.join("Program Files/Toontrack"),
                    c.join("Program Files (x86)/Toontrack"),
                    c.join("users/Public/Documents/Toontrack"),
                ]);
                for user in children(&c.join("users")) {
                    out.push(user.join("Documents/Toontrack"));
                }
            }
        }
        dedup_dirs(&mut out);
        out
    }

    /// Absolute POSIX or Windows paths in free text.
    #[must_use]
    pub fn paths_in(text: &str) -> Vec<String> {
        text.split(['"', '<', '>', '=', '\n', '\r', '\t', '\0'])
        .map(str::trim)
        .filter(|t| {
            (t.starts_with('/') && t.len() > 1)
                || matches!(t.as_bytes(), [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic())
        })
        .map(|t| t.trim_end_matches(['/', '\\']).to_owned())
        .collect()
    }
}

#[cfg(all(feature = "compat", unix, not(target_os = "macos")))]
pub use compat_registrations::in_prefix;
#[cfg(feature = "compat")]
pub use compat_registrations::{
    ample_inst_dirs, ample_inst_dirs_in, ample_inst_xml, hfs_path, paths_in, plist_dirs, reg_file,
    reg_query, registered, service_center_xml, toontrack_paths, toontrack_plist_dirs,
    toontrack_reg_file, toontrack_reg_query, uvi_reg_file, uvi_soundbank_folders, wine_path,
};

// ---------------------------------------------------------------------------
// Flatpak.

/// The Flatpak app id KONTRA runs inside, if any.
#[must_use]
pub fn flatpak_app() -> Option<String> {
    std::env::var("FLATPAK_ID")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| flatpak_id(&std::fs::read_to_string("/.flatpak-info").ok()?))
}

/// The `name=` of the `[Application]` group of a `.flatpak-info`.
#[must_use]
pub fn flatpak_id(info: &str) -> Option<String> {
    let mut app = false;
    for line in info.lines().map(str::trim) {
        if line.starts_with('[') {
            app = line == "[Application]";
        } else if app && let Some(name) = line.strip_prefix("name=") {
            return Some(name.trim().to_owned());
        }
    }
    None
}

/// The command that lets Flatpak app `app` read `path`.
#[must_use]
pub fn flatpak_hint(path: &Path, app: &str) -> String {
    let path = path.display().to_string();
    let quoted = if path.contains([' ', '\'', '"']) {
        format!("'{}'", path.replace('\'', r"'\''"))
    } else {
        path
    };
    format!(
        "Sandboxed (Flatpak): run  flatpak override --user --filesystem={quoted} {app}  then restart the DAW."
    )
}

// ---------------------------------------------------------------------------
// Pluggable library discovery providers (core vs. compat).

/// Whether a discovery provider scans open/native core formats or third-party compat ecosystems.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiscoveryTier {
    /// Native `.kontra`, open formats (`SFZ`, `SF2`, `DecentSampler`, `Hydrogen`), and sample folders.
    Core,
    /// Third-party compatibility ecosystems (Kontakt/Native Access, UVI, Toontrack, Wine prefixes).
    Compat,
}

/// Pluggable discovery backend that locates library roots on the host machine.
pub trait LibraryDiscoveryProvider: Send + Sync + 'static {
    /// Short stable identifier for diagnostics (e.g. `"core"`, `"compat"`).
    fn name(&self) -> &'static str;
    /// Open core vs. third-party compatibility tier.
    fn tier(&self) -> DiscoveryTier;
    /// Well-known or OS-registered roots found without walking the filesystem.
    fn registered_roots(&self) -> Vec<Root>;
    /// Discovers library roots by walking `starts` within `limits`.
    fn walk_roots(&self, _starts: &[PathBuf], _limits: Limits, _progress: &Progress) -> Vec<Root> {
        Vec::new()
    }
    /// Installed external player executables (compat providers only).
    fn player_executables(&self) -> Vec<PathBuf> {
        Vec::new()
    }
}

/// Open/native discovery provider: finds `.kontra`, `SFZ`, `SF2`, `DecentSampler`,
/// `Hydrogen`, and audio sample folders with zero Kontakt/UVI/OS-registry coupling.
#[derive(Clone, Copy, Debug, Default)]
pub struct CoreDiscoveryProvider;

impl CoreDiscoveryProvider {
    /// Walks `starts` for open/native instruments and sample folders (no `.nicnt`/`.nkr`/`.ufs`).
    #[must_use]
    pub fn walk_open(starts: &[PathBuf], limits: Limits, progress: &Progress) -> Vec<Hit> {
        let starts: Vec<PathBuf> = starts
            .iter()
            .filter(|p| p.is_dir() && !is_excluded_system_or_temp(p))
            .cloned()
            .collect();
        let visited = Mutex::new(HashSet::new());
        let hits = Mutex::new(Vec::new());
        let seen = std::sync::atomic::AtomicUsize::new(0);
        par_walk(
            starts.into_iter().map(|dir| (dir, 0usize)).collect(),
            threads(),
            |(dir, depth)| {
                if progress.canceled()
                    || limits.deadline.is_some_and(|t| Instant::now() >= t)
                    || limits
                        .folders
                        .is_some_and(|n| seen.load(Ordering::Relaxed) >= n)
                {
                    return Vec::new();
                }
                let Ok(canonical) = std::fs::canonicalize(&dir) else {
                    return Vec::new();
                };
                if !lock(&visited).insert(canonical) {
                    return Vec::new();
                }
                seen.fetch_add(1, Ordering::Relaxed);
                let Ok(entries) = std::fs::read_dir(&dir) else {
                    return Vec::new();
                };
                let (mut presets, mut banks, mut audio) = (0usize, 0usize, 0usize);
                let mut has_samples_dir = false;
                let mut subdirs = Vec::new();
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_lowercase();
                    if name.starts_with('.') {
                        continue;
                    }
                    let Ok(kind) = entry.file_type() else {
                        continue;
                    };
                    if kind.is_dir() {
                        if name == "samples" {
                            has_samples_dir = true;
                        }
                        let child = entry.path();
                        if !JUNK.contains(&name.as_str()) && !is_excluded_system_or_temp(&child) {
                            subdirs.push(child);
                        }
                    } else if kind.is_file() {
                        if name == "drumkit.xml" {
                            presets += 1;
                            continue;
                        }
                        let e = Path::new(&name)
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("");
                        if CORE_PRESETS.contains(&e) {
                            presets += 1;
                        } else if CORE_BANKS.contains(&e) {
                            banks += 1;
                        } else if CORE_AUDIO.contains(&e) {
                            audio += 1;
                        }
                    }
                }
                let hit =
                    presets > 0 || banks > 0 || (audio > 0 && depth > 0 && subdirs.is_empty());
                if hit {
                    let standalone = (presets > 0 && has_samples_dir)
                        || banks > 0
                        || (presets == 0 && audio > 0);
                    lock(&hits).push(Hit { dir, standalone });
                    return Vec::new();
                }
                if limits.depth.is_some_and(|d| depth >= d) {
                    return Vec::new();
                }
                subdirs.sort();
                subdirs.into_iter().rev().map(|d| (d, depth + 1)).collect()
            },
        );
        let mut hits = hits.into_inner().unwrap_or_else(PoisonError::into_inner);
        hits.sort();
        hits.dedup();
        hits
    }
}

impl LibraryDiscoveryProvider for CoreDiscoveryProvider {
    fn name(&self) -> &'static str {
        "core"
    }

    fn tier(&self) -> DiscoveryTier {
        DiscoveryTier::Core
    }

    fn registered_roots(&self) -> Vec<Root> {
        let mut out = Vec::new();
        if let Some(home) = dirs::home_dir() {
            for rel in [
                "Music/KONTRA",
                "Documents/KONTRA",
                "Music/SFZ",
                "Music/SoundFonts",
                "Music/DecentSampler",
                "Music/Samples",
            ] {
                let candidate = home.join(rel);
                if candidate.is_dir() {
                    out.push(Root {
                        path: candidate,
                        single: false,
                        auto: true,
                    });
                }
            }
        }
        finalize_roots(out)
    }

    fn walk_roots(&self, starts: &[PathBuf], limits: Limits, progress: &Progress) -> Vec<Root> {
        let hits = Self::walk_open(starts, limits, progress);
        group(&hits, starts)
    }
}

/// Third-party compatibility discovery provider: Kontakt/Native Access OS
/// registry, Service Center XMLs, `.nicnt`/`.nkr`, Wine prefixes, UVI prefs,
/// and Toontrack SDX folders.
#[cfg(feature = "compat")]
#[derive(Clone, Copy, Debug, Default)]
pub struct CompatDiscoveryProvider;

#[cfg(feature = "compat")]
impl LibraryDiscoveryProvider for CompatDiscoveryProvider {
    fn name(&self) -> &'static str {
        "compat"
    }

    fn tier(&self) -> DiscoveryTier {
        DiscoveryTier::Compat
    }

    fn registered_roots(&self) -> Vec<Root> {
        registered()
            .into_iter()
            .map(|path| Root {
                path,
                single: false,
                auto: true,
            })
            .collect()
    }

    fn walk_roots(&self, starts: &[PathBuf], limits: Limits, progress: &Progress) -> Vec<Root> {
        let hits = walk(starts, limits, progress);
        group(&hits, starts)
    }

    fn player_executables(&self) -> Vec<PathBuf> {
        crate::kontakt::candidates()
    }
}

/// Composable registry of [`LibraryDiscoveryProvider`]s.
///
/// Use [`DiscoveryRegistry::core`] for a clean open/native sampler build with
/// zero Kontakt/UVI/OS-registry scanning, or [`DiscoveryRegistry::full`] for
/// full compatibility discovery.
#[derive(Default)]
pub struct DiscoveryRegistry {
    providers: Vec<Box<dyn LibraryDiscoveryProvider>>,
}

impl DiscoveryRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registry containing only open/native discovery ([`CoreDiscoveryProvider`]).
    #[must_use]
    pub fn core() -> Self {
        let mut reg = Self::new();
        reg.register(CoreDiscoveryProvider);
        reg
    }

    /// Registry containing both core and third-party compat discovery providers
    /// (when the `compat` feature is enabled; equivalent to [`Self::core`] otherwise).
    #[must_use]
    pub fn full() -> Self {
        #[cfg(feature = "compat")]
        {
            let mut reg = Self::core();
            reg.register(CompatDiscoveryProvider);
            reg
        }
        #[cfg(not(feature = "compat"))]
        {
            Self::core()
        }
    }

    pub fn register<P: LibraryDiscoveryProvider>(&mut self, provider: P) -> &mut Self {
        self.providers.push(Box::new(provider));
        self
    }

    #[must_use]
    pub fn providers(&self) -> &[Box<dyn LibraryDiscoveryProvider>] {
        &self.providers
    }

    #[must_use]
    pub fn registered_roots(&self) -> Vec<Root> {
        let mut out = Vec::new();
        for p in &self.providers {
            out.extend(p.registered_roots());
        }
        finalize_roots(out)
    }

    #[must_use]
    pub fn walk_roots(&self, starts: &[PathBuf], limits: Limits, progress: &Progress) -> Vec<Root> {
        let mut out = Vec::new();
        for p in &self.providers {
            if progress.canceled() {
                return Vec::new();
            }
            out.extend(p.walk_roots(starts, limits, progress));
        }
        finalize_roots(out)
    }

    #[must_use]
    pub fn quick(&self, progress: &Progress) -> Vec<Root> {
        let starts = starts();
        let limits = Limits {
            depth: Some(3),
            deadline: Some(Instant::now() + std::time::Duration::from_millis(1500)),
            folders: Some(40_000),
        };
        let walked = self.walk_roots(&starts, limits, progress);
        if progress.canceled() {
            return Vec::new();
        }
        let mut roots = self.registered_roots();
        roots.extend(walked);
        finalize_roots(roots)
    }

    #[must_use]
    pub fn player_executables(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for p in &self.providers {
            for exe in p.player_executables() {
                if seen.insert(crate::path_identity(&exe)) {
                    out.push(exe);
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Fast cross-platform staged auto-detect (Stage 1 + Stage 2 + Stage 3).

const AUTO_DETECT_DEADLINE_MS: u64 = 1_500;
const AUTO_DETECT_MAX_DIRS: usize = 8_000;
const AUTO_DETECT_STAGE2_DEPTH: usize = 2;

const GENERIC_ROOT_NAMES: &[&str] = &[
    "documents",
    "my documents",
    "music",
    "my music",
    "desktop",
    "downloads",
    "home",
    "users",
    "shared",
    "public",
    "programdata",
    "program files",
    "program files (x86)",
    "application support",
    "library",
    "appdata",
    "roaming",
    "local",
    "volumes",
    "mnt",
    "media",
    "tmp",
    "temp",
];

const LIBRARY_CONTAINER_NAMES: &[&str] = &[
    "kontakt",
    "native instruments",
    "uvi",
    "uvisoundbanks",
    "uvi soundbanks",
    "soundbanks",
    "soundbank",
    "toontrack",
    "ample",
    "ample sound",
    "sfz",
    "soundfonts",
    "soundfont",
    "decentsampler",
    "decent sampler",
    "hydrogen",
    "kontra",
    "libraries",
    "sample libraries",
    "samples",
];

/// Returns `true` when `path` is a generic OS, user, or mount-point root that
/// consolidation must NEVER collapse sibling folders into.
#[must_use]
fn is_generic_root(path: &Path, home: Option<&Path>) -> bool {
    if path.parent().is_none() || is_excluded_system_or_temp(path) {
        return true;
    }
    let id = crate::path_identity(path);
    if home.is_some_and(|h| crate::path_identity(h) == id) {
        return true;
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str())
        && GENERIC_ROOT_NAMES.contains(&name.to_ascii_lowercase().as_str())
    {
        return true;
    }
    // Reject top-level mount roots and user home roots (`/data`, `/Volumes/<vol>`,
    // `/mnt/<vol>`, `/media/<vol>`, `/media/<user>/<vol>`, `/run/media/<user>/<vol>`,
    // `/home/<user>`, `/Users/<user>`, `C:\Users\<user>`).
    let comps: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    match comps.as_slice() {
        [] | [_] => true,
        [a, _] if matches!(a.as_str(), "home" | "users" | "volumes" | "mnt" | "media") => true,
        [a, _, _] if a == "media" => true,
        [a, b, _, _] if a == "run" && b == "media" => true,
        _ => false,
    }
}

fn is_library_container_name(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| LIBRARY_CONTAINER_NAMES.contains(&n.to_ascii_lowercase().as_str()))
}

struct ProbeBudget<'a> {
    progress: &'a Progress,
    deadline: Instant,
    max_dirs: usize,
    dirs_seen: usize,
}

impl ProbeBudget<'_> {
    fn exhausted(&self) -> bool {
        self.progress.canceled()
            || self.dirs_seen >= self.max_dirs
            || Instant::now() >= self.deadline
    }
}

/// Bounded probe (depth <= `max_depth`, zero symlink loops) checking whether
/// `dir` contains at least one real library marker.
fn has_library_marker(dir: &Path, max_depth: usize, budget: &mut ProbeBudget<'_>) -> bool {
    let mut visited = HashSet::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((cur, depth)) = stack.pop() {
        if budget.exhausted() || is_excluded_system_or_temp(&cur) {
            if budget.exhausted() {
                return false;
            }
            continue;
        }
        let id = crate::path_identity(&cur);
        if !visited.insert(id) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&cur) else {
            continue;
        };
        budget.dirs_seen += 1;
        budget.progress.folders.fetch_add(1, Ordering::Relaxed);
        #[cfg(feature = "compat")]
        let (mut sdx_name, mut sdx_sounds) = (false, false);
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                #[cfg(feature = "compat")]
                if name == "sounds" {
                    sdx_sounds = true;
                }
                let path = entry.path();
                if depth < max_depth
                    && !JUNK.contains(&name.as_str())
                    && !is_excluded_system_or_temp(&path)
                {
                    subdirs.push(path);
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            if name == "drumkit.xml" {
                return true;
            }
            #[cfg(feature = "compat")]
            {
                if name == "name" {
                    sdx_name = true;
                } else if name.starts_with("stackpack") {
                    sdx_sounds = true;
                } else if name.ends_with("_dbconfig.cf") {
                    return true;
                }
                let e = ext_of(&name);
                if e == "nicnt"
                    || e == "ascf"
                    || (e == "pak" && crate::unsupported_pack(&entry.path()))
                    || BANKS.contains(&e.as_str())
                    || is_preset_ext(&e)
                {
                    return true;
                }
            }
            #[cfg(not(feature = "compat"))]
            {
                let e = Path::new(&name)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("");
                if CORE_BANKS.contains(&e) || CORE_PRESETS.contains(&e) {
                    return true;
                }
            }
        }
        #[cfg(feature = "compat")]
        if sdx_name && sdx_sounds && crate::toontrack_title(&cur).is_some() {
            return true;
        }
        if depth < max_depth {
            subdirs.sort();
            stack.extend(subdirs.into_iter().rev().map(|d| (d, depth + 1)));
        }
    }
    false
}

/// Consolidates raw detected library paths into clean, deduplicated roots:
///
/// 1. Promotes leaf library hits to their container parent (e.g. 20 Kontakt
///    libraries -> `Kontakt`).
/// 2. Collapses multi-format sibling category folders to their non-generic hub
///    (e.g. `/storage/Libraries/{Kontakt,UVI,SFZ,Ample}` -> `/storage/Libraries`).
/// 3. Never collapses into generic OS/user/mount roots (`~`, `/`, `Documents`,
///    `Music`, `/Users/Shared`, drive roots, or `ProgramData`).
#[must_use]
pub fn consolidate_detected_roots(hits: &[PathBuf]) -> Vec<Root> {
    consolidate_detected_roots_with_home(hits, dirs::home_dir().as_deref())
}

/// Like [`consolidate_detected_roots`], with an explicit `home` path for
/// deterministic testing.
#[must_use]
pub fn consolidate_detected_roots_with_home(hits: &[PathBuf], home: Option<&Path>) -> Vec<Root> {
    let dedup = |items: Vec<PathBuf>| -> Vec<PathBuf> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for p in items {
            if seen.insert(crate::path_identity(&p)) {
                out.push(p);
            }
        }
        out
    };

    // Pass 1: promote leaf library hits to their container parent.
    let initial = dedup(hits.to_vec());
    let mut parent_counts: std::collections::HashMap<PathBuf, usize> =
        std::collections::HashMap::new();
    for hit in &initial {
        if let Some(parent) = hit.parent() {
            *parent_counts
                .entry(crate::path_identity(parent))
                .or_insert(0) += 1;
        }
    }
    let promoted: Vec<PathBuf> = initial
        .into_iter()
        .map(|hit| match hit.parent() {
            Some(parent)
                if !is_generic_root(parent, home)
                    && (parent_counts
                        .get(&crate::path_identity(parent))
                        .copied()
                        .unwrap_or(0)
                        >= 2
                        || is_library_container_name(parent)) =>
            {
                parent.to_path_buf()
            }
            _ => hit,
        })
        .collect();
    let after_p1 = dedup(promoted);

    // Pass 2: collapse multi-format sibling category folders into their
    // non-generic hub (e.g. `.../Libraries/{Kontakt,UVI,SFZ,Ample}` -> `.../Libraries`).
    let mut hub_counts: std::collections::HashMap<PathBuf, usize> =
        std::collections::HashMap::new();
    for dir in &after_p1 {
        if let Some(parent) = dir.parent() {
            *hub_counts.entry(crate::path_identity(parent)).or_insert(0) += 1;
        }
    }
    let collapsed: Vec<PathBuf> = after_p1
        .into_iter()
        .map(|dir| match dir.parent() {
            Some(parent)
                if !is_generic_root(parent, home)
                    && hub_counts
                        .get(&crate::path_identity(parent))
                        .copied()
                        .unwrap_or(0)
                        >= 2 =>
            {
                parent.to_path_buf()
            }
            _ => dir,
        })
        .collect();

    let mut roots: Vec<Root> = dedup(collapsed)
        .into_iter()
        .map(|path| Root {
            path,
            single: false,
            auto: true,
        })
        .collect();
    crate::normalize_roots(&mut roots);
    roots.sort_by(|a, b| a.path.cmp(&b.path));
    roots
}

fn well_known_candidates(existing: &[Root]) -> Vec<PathBuf> {
    const MUSIC_SUBS: &[&str] = &[
        "KONTRA",
        "Kontakt",
        "UVI",
        "UVI Soundbanks",
        "UVISoundBanks",
        "SFZ",
        "SoundFonts",
        "DecentSampler",
        "Samples",
        "Libraries",
        "Sample Libraries",
        "Toontrack",
        "Ample",
        "Ample Sound",
    ];
    const DOC_SUBS: &[&str] = &[
        "KONTRA",
        "Native Instruments",
        "UVI",
        "UVI Soundbanks",
        "UVISoundBanks",
        "Toontrack",
        "Ample Sound",
        "Libraries",
        "Sample Libraries",
    ];
    const VOLUME_SUBS: &[&str] = &[
        "Libraries",
        "Sample Libraries",
        "Kontakt",
        "UVI",
        "UVI Soundbanks",
        "UVISoundBanks",
        "SFZ",
        "SoundFonts",
        "DecentSampler",
        "Toontrack",
        "Ample",
        "Ample Sound",
        "Audio/Libraries",
        "Audio/Sample Libraries",
    ];

    let mut out = Vec::new();
    let home = dirs::home_dir();
    if let Some(home) = &home {
        let music = home.join("Music");
        out.push(music.clone());
        for sub in MUSIC_SUBS {
            out.push(music.join(sub));
        }
        let docs = home.join("Documents");
        for sub in DOC_SUBS {
            out.push(docs.join(sub));
        }
        if let Some(sys_docs) = dirs::document_dir()
            && sys_docs != docs
        {
            for sub in DOC_SUBS {
                out.push(sys_docs.join(sub));
            }
        }
        for rel in [
            "Libraries",
            "Sample Libraries",
            "Audio/Libraries",
            "Audio/Sample Libraries",
        ] {
            out.push(home.join(rel));
        }
    }

    if cfg!(target_os = "macos") {
        let shared = Path::new("/Users/Shared");
        for sub in DOC_SUBS {
            out.push(shared.join(sub));
        }
        for vol in children(Path::new("/Volumes")) {
            for sub in VOLUME_SUBS {
                out.push(vol.join(sub));
            }
        }
    } else if cfg!(windows) {
        let public_docs = std::env::var_os("PUBLIC")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"))
            .join("Documents");
        for sub in DOC_SUBS {
            out.push(public_docs.join(sub));
        }
        for letter in b'C'..=b'Z' {
            let drive = PathBuf::from(format!("{}:\\", letter as char));
            if drive.is_dir() {
                for sub in VOLUME_SUBS {
                    out.push(drive.join(sub));
                }
            }
        }
    } else if cfg!(target_os = "linux") {
        let mut mounts = Vec::new();
        if let Ok(text) = std::fs::read_to_string("/proc/self/mounts") {
            for mp in mount_points(&text) {
                if mp != Path::new("/") {
                    mounts.push(mp);
                }
            }
        }
        let user = std::env::var("USER").unwrap_or_default();
        for parent in [
            "/mnt".to_owned(),
            "/media".to_owned(),
            format!("/media/{user}"),
            format!("/run/media/{user}"),
        ] {
            mounts.extend(children(Path::new(&parent)));
        }
        dedup_dirs(&mut mounts);
        for mp in mounts {
            for sub in VOLUME_SUBS {
                out.push(mp.join(sub));
            }
            // Check 1-level child containers on non-system mounts (e.g. `<mount>/main/Libraries`).
            for top in children(&mp) {
                let name = top
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                if name.starts_with('.') || JUNK.contains(&name.as_str()) {
                    continue;
                }
                out.push(top.join("Libraries"));
                out.push(top.join("Sample Libraries"));
            }
        }
    }

    // Sibling-of-existing-roots parent check (when parent is a non-generic hub).
    for root in existing {
        if let Some(parent) = root.path.parent()
            && !is_generic_root(parent, home.as_deref())
        {
            out.extend(children(parent));
        }
    }

    dedup_dirs(&mut out);
    out
}

/// Fast, cross-platform staged library auto-detection (capped at 1.5s / 8,000
/// directories, zero symlink loops):
///
/// - **Stage 1:** Authoritative vendor metadata (NI Service Center XML /
///   registry / plist / Wine, UVI prefs / registry / Wine, Toontrack paths,
///   Ample Sound `*_inst.xml` `InstDir` + `Documents/Ample Sound/` presets).
/// - **Stage 2:** Standard well-known library roots (depth <= 2, accepted only
///   when >= 1 real library marker exists) plus non-generic siblings of
///   `existing` roots.
/// - **Stage 3:** [`consolidate_detected_roots`] promotes leaf hits to category
///   parents and collapses multi-format sibling categories into non-generic hubs.
#[must_use]
pub fn auto_detect(existing: &[Root], progress: &Progress) -> Vec<Root> {
    let mut budget = ProbeBudget {
        progress,
        deadline: Instant::now() + std::time::Duration::from_millis(AUTO_DETECT_DEADLINE_MS),
        max_dirs: AUTO_DETECT_MAX_DIRS,
        dirs_seen: 0,
    };
    let mut hits = Vec::new();
    let mut seen_candidates = HashSet::new();

    // Stage 1: Authoritative vendor metadata.
    let mut stage1 = Vec::new();
    #[cfg(feature = "compat")]
    {
        stage1.extend(registered());
        stage1.extend(toontrack_paths());
        stage1.extend(ample_inst_dirs());
    }
    stage1.extend(
        CoreDiscoveryProvider
            .registered_roots()
            .into_iter()
            .map(|r| r.path),
    );
    dedup_dirs(&mut stage1);

    for dir in stage1 {
        if budget.exhausted() {
            break;
        }
        let id = crate::path_identity(&dir);
        if !seen_candidates.insert(id) {
            continue;
        }
        *lock(&progress.root) = dir.clone();
        if has_library_marker(&dir, AUTO_DETECT_STAGE2_DEPTH, &mut budget) {
            progress.found.fetch_add(1, Ordering::Relaxed);
            hits.push(dir);
        }
    }

    // Stage 2: Well-known cross-platform library roots + siblings of existing roots.
    for dir in well_known_candidates(existing) {
        if budget.exhausted() {
            break;
        }
        let id = crate::path_identity(&dir);
        if !seen_candidates.insert(id) {
            continue;
        }
        *lock(&progress.root) = dir.clone();
        if has_library_marker(&dir, AUTO_DETECT_STAGE2_DEPTH, &mut budget) {
            progress.found.fetch_add(1, Ordering::Relaxed);
            hits.push(dir);
        }
    }

    if progress.canceled() {
        return Vec::new();
    }

    // Stage 3: Consolidate into clean, deduplicated non-overlapping roots.
    consolidate_detected_roots(&hits)
}

// ---------------------------------------------------------------------------
// Putting it together.

/// Roots found without asking: registrations + shallow walk (depth 3, 1.5s, 40k folders).
#[must_use]
pub fn quick(progress: &Progress) -> Vec<Root> {
    DiscoveryRegistry::full().quick(progress)
}

/// The whole machine, walked with no limit; cancel it through `progress`.
#[must_use]
pub fn machine(progress: &Progress) -> Vec<Root> {
    let starts = starts();
    #[cfg(feature = "compat")]
    {
        group(&walk(&starts, Limits::default(), progress), &starts)
    }
    #[cfg(not(feature = "compat"))]
    {
        DiscoveryRegistry::core().walk_roots(&starts, Limits::default(), progress)
    }
}

/// Merges `user` and non-hidden `auto` roots, deduplicated and normalized by canonical path.
#[must_use]
pub fn merge(user: &[Root], auto: &[Root], hidden: &[PathBuf]) -> Vec<Root> {
    let hidden_ids: HashSet<PathBuf> = hidden.iter().map(|p| crate::path_identity(p)).collect();
    let auto: Vec<Root> = auto
        .iter()
        .filter(|r| {
            !is_excluded_system_or_temp(&r.path)
                && !hidden_ids.contains(&crate::path_identity(&r.path))
        })
        .map(|r| Root {
            auto: true,
            ..r.clone()
        })
        .collect();
    let mut out = user.to_vec();
    out.extend(nest(auto, user));
    crate::normalize_roots(&mut out);
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn consolidate_promotes_leaves_and_collapses_siblings_into_non_generic_hub() {
        let home = Path::new("/home/alice");
        let hits = vec![
            PathBuf::from("/mnt/storage/AudioHub/Libraries/Kontakt/Areia"),
            PathBuf::from("/mnt/storage/AudioHub/Libraries/Kontakt/Pacific"),
            PathBuf::from("/mnt/storage/AudioHub/Libraries/Kontakt/Vista"),
            PathBuf::from("/mnt/storage/AudioHub/Libraries/UVI/FalconFactory"),
            PathBuf::from("/mnt/storage/AudioHub/Libraries/SFZ/VCSL"),
            PathBuf::from("/mnt/storage/AudioHub/Libraries/Ample/AGM_Library"),
        ];
        let consolidated = consolidate_detected_roots_with_home(&hits, Some(home));
        let paths: Vec<&Path> = consolidated.iter().map(|r| r.path.as_path()).collect();
        assert_eq!(paths, [Path::new("/mnt/storage/AudioHub/Libraries")]);
    }

    #[test]
    fn consolidate_never_collapses_into_generic_os_user_or_mount_roots() {
        let home = Path::new("/home/alice");
        let hits = vec![
            PathBuf::from("/home/alice/Documents/Native Instruments/LibA"),
            PathBuf::from("/home/alice/Documents/Ample Sound/AGVC"),
            PathBuf::from("/home/alice/Documents/Toontrack/SD3"),
            PathBuf::from("/home/alice/Music/Kontakt/LibB"),
            PathBuf::from("/home/alice/Music/SFZ/Strings"),
            PathBuf::from("/Users/Shared/Native Instruments/LibC"),
            PathBuf::from("/Users/Shared/UVISoundBanks/Bank1"),
        ];
        let consolidated = consolidate_detected_roots_with_home(&hits, Some(home));
        let paths: Vec<&Path> = consolidated.iter().map(|r| r.path.as_path()).collect();
        assert!(
            !paths.contains(&Path::new("/home/alice/Documents")),
            "must never collapse into Documents: {paths:?}"
        );
        assert!(
            !paths.contains(&Path::new("/home/alice/Music")),
            "must never collapse into Music: {paths:?}"
        );
        assert!(
            !paths.contains(&Path::new("/Users/Shared")),
            "must never collapse into /Users/Shared: {paths:?}"
        );
        assert!(
            !paths.contains(&home),
            "must never collapse into home: {paths:?}"
        );
        assert!(paths.contains(&Path::new("/home/alice/Documents/Native Instruments")));
        assert!(paths.contains(&Path::new("/home/alice/Documents/Ample Sound")));
        assert!(paths.contains(&Path::new("/home/alice/Documents/Toontrack")));
        assert!(paths.contains(&Path::new("/home/alice/Music/Kontakt")));
        assert!(paths.contains(&Path::new("/home/alice/Music/SFZ")));
    }

    #[cfg(feature = "compat")]
    #[test]
    fn ample_inst_xml_and_dirs_parse_instdir_wine_z_paths_and_state_presets() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<PROPERTIES>
  <VALUE name="InstDir" val="Z:\mnt\storage\Libraries\Ample\AGM_Library"/>
</PROPERTIES>"#;
        assert_eq!(
            ample_inst_xml(xml),
            vec![r"Z:\mnt\storage\Libraries\Ample\AGM_Library"]
        );

        let dir = std::env::temp_dir().join(format!(
            "kontra-ample-discover-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let ample_docs = dir.join("Documents/Ample Sound");
        let agm_lib = dir.join("Libraries/Ample/AGM_Library");
        std::fs::create_dir_all(ample_docs.join("AGM/Configs")).unwrap();
        std::fs::create_dir_all(ample_docs.join("AGM/Presets")).unwrap();
        std::fs::create_dir_all(&agm_lib).unwrap();
        let win_z = format!("Z:{}", agm_lib.to_string_lossy().replace('/', "\\"));
        std::fs::write(
            ample_docs.join("AGM/Configs/AGM_inst.xml"),
            format!(r#"<PROPERTIES><VALUE name="InstDir" val="{win_z}"/></PROPERTIES>"#),
        )
        .unwrap();
        std::fs::write(ample_docs.join("AGM/Presets/Default.agmstate"), "<Preset/>").unwrap();

        let found = ample_inst_dirs_in(&ample_docs, &[]);
        assert!(
            found.contains(&ample_docs),
            "expected Ample Sound presets root in {found:?}"
        );
        #[cfg(unix)]
        assert!(
            found.contains(&agm_lib),
            "expected Wine Z: InstDir resolved to {} in {found:?}",
            agm_lib.display()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn toontrack_parsers_extract_paths_from_registry_wine_and_plist() {
        let reg = r#"
HKEY_LOCAL_MACHINE\SOFTWARE\Toontrack\Superior\Superior3
    HomePath    REG_SZ    D:\Audio\Toontrack\Superior Drummer 3
    SoundPath   REG_SZ    D:\Audio\Toontrack\SL-Avatar
"#;
        assert_eq!(
            toontrack_reg_query(reg),
            vec![
                r"D:\Audio\Toontrack\Superior Drummer 3",
                r"D:\Audio\Toontrack\SL-Avatar",
            ]
        );

        let wine_reg = r#"
[Software\\Toontrack\\Superior\\EZDrummer] 1700000000
"HomePath"="C:\\ProgramData\\Toontrack\\EZDrummer"

[Software\\Wow6432Node\\Toontrack\\Superior\\Superior2] 1795613472
"SDIVersion"="2.5"
"SL_Path_SL-AVATAR"="D:\\Libraries\\Superior Drummer\\EZDrummer\\SL-Avatar"
"SL_PathB_SL-AVATAR"="D:\\Libraries\\Superior Drummer\\EZDrummer\\SL-Avatar"

[Software\\Wow6432Node\\Toontrack\\Superior\\Superior3] 1795613473
"SL_Path_SL-ROOMS"="E:\\Audio\\Toontrack\\SL-Rooms"
"#;
        assert_eq!(
            toontrack_reg_file(wine_reg),
            vec![
                r"C:\ProgramData\Toontrack\EZDrummer",
                r"D:\Libraries\Superior Drummer\EZDrummer\SL-Avatar",
                r"E:\Audio\Toontrack\SL-Rooms",
            ]
        );

        let plist = r#"
<dict>
  <key>HomePath</key>
  <string>/Library/Application Support/Toontrack/Superior3</string>
  <key>Libraries</key>
  <array>
    <string>/Volumes/Samples/Toontrack/SL-Rooms</string>
  </array>
</dict>
"#;
        assert_eq!(
            toontrack_plist_dirs(plist),
            vec![
                "/Library/Application Support/Toontrack/Superior3",
                "/Volumes/Samples/Toontrack/SL-Rooms",
            ]
        );
    }

    #[test]
    fn excludes_root_slash_and_temp_directories_from_discovery() {
        let temp_dir = std::env::temp_dir();
        assert!(is_excluded_system_or_temp(Path::new("/")));
        assert!(is_excluded_system_or_temp(Path::new("/tmp")));
        assert!(is_excluded_system_or_temp(&temp_dir));
        assert!(is_excluded_system_or_temp(Path::new("/mnt/drive/tmp")));
        assert!(is_excluded_system_or_temp(Path::new("/mnt/drive/Temp")));
        assert!(!is_excluded_system_or_temp(Path::new(
            "/mnt/drive/Libraries"
        )));

        // `starts()` must never include `/` or `/tmp` or `std::env::temp_dir()`.
        let detected_starts = starts();
        assert!(
            !detected_starts
                .iter()
                .any(|p| p == Path::new("/") || is_excluded_system_or_temp(p)),
            "discover::starts() must never include `/` or temp/system roots: {detected_starts:?}"
        );

        // Create a temporary fixture dir containing a nested `tmp/FakeLib` and `temp/FakeLib2`
        // alongside a real `Libraries/RealLib`, and prove neither `walk` nor `walk_open`
        // nor `has_library_marker` descends into `tmp` or `temp`, nor walks `/tmp` directly.
        let base = temp_dir.join(format!("kontra-exclude-tmp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for rel in [
            "tmp/SneakyLib/Preset.sfz",
            "temp/SneakyLib2/Preset.sfz",
            "Libraries/RealLib/Preset.sfz",
        ] {
            let p = base.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "").unwrap();
        }
        let progress = Progress::default();
        let open_hits = CoreDiscoveryProvider::walk_open(
            std::slice::from_ref(&base),
            Limits::default(),
            &progress,
        );
        assert!(
            open_hits.iter().any(|h| h.dir.ends_with("RealLib")),
            "real library must still be found: {open_hits:?}"
        );
        assert!(
            !open_hits
                .iter()
                .any(|h| h.dir.ends_with("SneakyLib") || h.dir.ends_with("SneakyLib2")),
            "walk_open must never descend into tmp/ or temp/: {open_hits:?}"
        );

        // Walking `/` or `/tmp` or `std::env::temp_dir()` directly must return 0 hits.
        let direct_tmp_hits = CoreDiscoveryProvider::walk_open(
            &[PathBuf::from("/"), PathBuf::from("/tmp"), temp_dir.clone()],
            Limits {
                depth: Some(1),
                folders: Some(32),
                ..Limits::default()
            },
            &Progress::default(),
        );
        assert!(
            direct_tmp_hits.is_empty(),
            "walk_open on `/` or `/tmp` must produce zero hits: {direct_tmp_hits:?}"
        );

        #[cfg(feature = "compat")]
        {
            let compat_hits = walk(
                std::slice::from_ref(&base),
                Limits::default(),
                &Progress::default(),
            );
            assert!(compat_hits.iter().any(|h| h.dir.ends_with("RealLib")));
            assert!(
                !compat_hits
                    .iter()
                    .any(|h| h.dir.ends_with("SneakyLib") || h.dir.ends_with("SneakyLib2"))
            );
            let direct_compat = walk(
                &[PathBuf::from("/"), PathBuf::from("/tmp"), temp_dir.clone()],
                Limits {
                    depth: Some(1),
                    folders: Some(32),
                    ..Limits::default()
                },
                &Progress::default(),
            );
            assert!(direct_compat.is_empty());
        }

        // `has_library_marker` must ignore `tmp/` and `/tmp`.
        let mut budget = ProbeBudget {
            progress: &Progress::default(),
            deadline: Instant::now() + std::time::Duration::from_secs(2),
            max_dirs: 64,
            dirs_seen: 0,
        };
        assert!(!has_library_marker(&base.join("tmp"), 2, &mut budget));
        assert!(!has_library_marker(Path::new("/tmp"), 2, &mut budget));

        // `group()` must never promote `/tmp` as a root.
        let grouped = group(
            &[
                Hit {
                    dir: PathBuf::from("/tmp"),
                    standalone: true,
                },
                Hit {
                    dir: PathBuf::from("/tmp/SomeTempLib"),
                    standalone: true,
                },
            ],
            &[],
        );
        assert!(
            !grouped.iter().any(|r| r.path == Path::new("/tmp")),
            "group() must never promote /tmp as a root: {grouped:?}"
        );

        // `merge()` must strip `/tmp` and `temp_dir` from `auto` roots while preserving `user` roots.
        let user = vec![Root {
            path: PathBuf::from("/mnt/audio/Libraries"),
            single: false,
            auto: false,
        }];
        let auto = vec![
            Root {
                path: PathBuf::from("/tmp"),
                single: false,
                auto: true,
            },
            Root {
                path: temp_dir.clone(),
                single: false,
                auto: true,
            },
            Root {
                path: PathBuf::from("/mnt/audio/AutoLibs"),
                single: false,
                auto: true,
            },
        ];
        let merged = merge(&user, &auto, &[]);
        assert!(
            !merged
                .iter()
                .any(|r| r.path == Path::new("/tmp") || r.path == temp_dir),
            "merge() must strip /tmp and temp_dir from auto roots: {merged:?}"
        );
        assert!(
            merged
                .iter()
                .any(|r| r.path == Path::new("/mnt/audio/AutoLibs"))
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
