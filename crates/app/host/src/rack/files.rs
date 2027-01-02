//! Array files scripts load or save by path after `on init`
//! (`load_array_str`, `save_array_str`): the engine queues the request, the
//! rack reads or writes the file here, off the audio thread, and answers.
//!
//! A save never writes into a library: saved arrays go under the rack's
//! save folder ([`Rack::set_saves`]; the plugin's is [`user_saves`]) at the
//! path the script named, and a later load of that path reads the saved
//! file first. A rack with no save folder (a test, a tool) writes nothing:
//! its saves report failure.

use std::borrow::Cow;
#[cfg(any(feature = "compat", test))]
use std::fmt;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use kontra_engine::Text;
use kontra_engine::files::{self, ArrayKind, FileReply, FileRequest};

use super::{Command, Rack};

/// Maximum distinct missing `.nka`/`.mid` file paths recorded per part.
pub(crate) const MAX_MISSING_FILES: usize = 32;

/// Internal sentinel path used by [`Rack::request_midi_export`] to write a temp
/// `.mid` file for `ui_label` outbound drag-and-drop without firing KSP `on async_complete`.
pub(super) const MIDI_DND_EXPORT_TAG: &str = "__kontra_dnd_export__.mid";

/// Safe basename for a drag-out MIDI file: keep the user-visible name, drop
/// any path component and unsafe characters, and ensure a `.mid` extension.
fn export_file_name(raw: &str) -> String {
    let leaf = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let mut name: String = leaf
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    while name.ends_with('.') || name.ends_with(' ') {
        name.pop();
    }
    if name.is_empty() || name == "." || name == ".." {
        name = "midi".into();
    }
    if !name.to_ascii_lowercase().ends_with(".mid") && !name.to_ascii_lowercase().ends_with(".midi")
    {
        name.push_str(".mid");
    }
    name
}

/// Reads the array files a script names: what it saved under `saves`,
/// else the library's, relative to its resource container folder `rc`
/// without case ([`read`]), in the library's `Data` folder (`load_array` /
/// `save_array` mode 1: `Samples/Data` beside the resource container), or
/// inside the instrument's `.nkr` resource container (`resources`).
///
/// Failed lookups for valid `.nka`/`.mid` paths are recorded (deduplicated,
/// bounded to [`MAX_MISSING_FILES`]) in `missing` so part diagnostics and
/// telemetry report them honestly. Note that [`files::Files::read`] is only
/// called during `Engine::new` (`on init`) and off-RT in [`Rack::files`],
/// never on the audio thread.
#[derive(Default)]
#[cfg(any(feature = "compat", test))]
pub(crate) struct DiskFiles {
    pub(crate) saves: Option<PathBuf>,
    pub(crate) rc: Option<Text>,
    pub(crate) data: Option<Arc<[PathBuf]>>,
    #[cfg(feature = "compat")]
    pub(crate) resources: Option<Arc<Mutex<kontra_format_kontakt::Resources>>>,
    pub(crate) missing: Arc<Mutex<Vec<String>>>,
}

#[cfg(any(feature = "compat", test))]
impl fmt::Debug for DiskFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = f.debug_struct("DiskFiles");
        s.field("saves", &self.saves)
            .field("rc", &self.rc)
            .field("data", &self.data);
        #[cfg(feature = "compat")]
        s.field("has_resources", &self.resources.is_some());
        s.field("missing", &self.missing_files()).finish()
    }
}

#[cfg(any(feature = "compat", test))]
impl DiskFiles {
    /// Snapshot of deduplicated missing `.nka`/`.mid` file paths recorded so far.
    #[must_use]
    pub(crate) fn missing_files(&self) -> Vec<String> {
        self.missing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

pub(crate) fn record_missing(log: &Mutex<Vec<String>>, path: &str) {
    let norm = normalize_separators(path);
    let trimmed = norm.trim();
    if trimmed.is_empty() {
        return;
    }
    let mut guard = log.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= MAX_MISSING_FILES {
        return;
    }
    if !guard.iter().any(|p| p.eq_ignore_ascii_case(trimmed)) {
        guard.push(trimmed.to_owned());
    }
}

#[cfg(any(feature = "compat", test))]
impl files::Files for DiskFiles {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        #[cfg(feature = "compat")]
        let res = self.resources.as_deref();
        #[cfg(not(feature = "compat"))]
        let res = None;
        read_with_resources(
            self.saves.as_deref(),
            self.rc.as_ref().map(Text::as_str),
            self.data.as_deref(),
            res,
            Some(&self.missing),
            path,
        )
    }
}

/// Keep all existing roots. A library can ship only some of its files
/// locally and install the rest in the user's application data directory.
pub(crate) fn data_folder(source: Option<&Path>) -> Option<Arc<[PathBuf]>> {
    #[cfg(target_os = "macos")]
    let bases = [
        dirs::data_dir(),
        Some(PathBuf::from("/Library/Application Support")),
        #[cfg(feature = "compat")]
        dirs::home_dir().map(|p| p.join("Documents/Native Instruments")),
    ];
    #[cfg(windows)]
    let bases = [
        dirs::data_local_dir(),
        dirs::data_dir(),
        std::env::var_os("PUBLIC").map(|p| PathBuf::from(p).join("Documents")),
    ];
    #[cfg(not(any(windows, target_os = "macos")))]
    let bases = [dirs::data_dir()];
    data_folders(source?, bases.into_iter().flatten())
}

fn data_folders(source: &Path, bases: impl Iterator<Item = PathBuf>) -> Option<Arc<[PathBuf]>> {
    use kontra_format::paths::resolve_case_insensitive_bounded as resolve;
    let parent = source.parent()?;
    let root = parent
        .ancestors()
        .find(|dir| {
            dir.file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("Instruments"))
        })
        .and_then(Path::parent);
    // Unmarked bundles historically allow patches up to three folders
    // below Data. Stop at the first such bundle, never at a sibling.
    let mut library = root.unwrap_or(parent);
    let mut folders = Vec::new();
    for (depth, dir) in parent.ancestors().enumerate() {
        for rel in ["Samples/Data", "Data"] {
            if let Some(folder) = resolve(dir, dir, rel, None).filter(|p| p.is_dir()) {
                folders.push(folder);
            }
        }
        if root.is_none() && !folders.is_empty() {
            library = dir;
            break;
        }
        if Some(dir) == root || (root.is_none() && depth == 3) {
            break;
        }
    }
    // Never search other libraries by filename. Dots in a library's
    // directory name are significant, so keep the complete component.
    if let Some(name) = library.file_name().and_then(|n| n.to_str())
        && !name.contains(['|', '\\'])
        && name.trim() == name
    {
        let rel = format!("{name}/Data");
        for base in bases {
            if let Some(folder) = resolve(&base, &base, &rel, None).filter(|p| p.is_dir()) {
                folders.push(folder);
            }
        }
    }
    (!folders.is_empty()).then(|| folders.into())
}

fn read_data(folders: &[PathBuf], name: &str) -> Option<Vec<u8>> {
    let mut parts = name
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .peekable();
    while parts.next_if_eq(&"..").is_some() {}
    let _ = parts.next_if(|p| p.eq_ignore_ascii_case("Samples"));
    let stripped = parts
        .next_if(|p| p.eq_ignore_ascii_case("Data"))
        .map(|_| parts.collect::<Vec<_>>().join("/"));
    folders.iter().find_map(|dir| {
        std::iter::once(name)
            .chain(stripped.as_deref())
            .find_map(|rel| {
                let file =
                    kontra_format::paths::resolve_case_insensitive_bounded(dir, dir, rel, None)?;
                bounded(&file)
            })
    })
}

/// The user's own save folder for scripts' arrays, for the plugin's rack.
#[must_use]
pub fn user_saves() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("kontra/arrays"))
}

/// Normalizes Windows backslashes (`\`) to POSIX separators (`/`) so paths
/// like `"Data\\mappings.nka"` resolve cleanly on Linux and macOS.
fn normalize_separators(path: &str) -> Cow<'_, str> {
    if path.contains('\\') {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

/// Only array (`.nka`) and MIDI (`.mid`, `.midi`) files: a script names
/// nothing else to read or write.
fn nka(path: &str) -> Option<&Path> {
    let path = Path::new(path);
    let ext = path.extension()?;
    ["nka", "mid", "midi"]
        .iter()
        .any(|e| ext.eq_ignore_ascii_case(e))
        .then_some(path)
}

/// Where a save of `path` goes under `saves`.
pub(super) fn saved(saves: Option<&Path>, path: &Path) -> Option<PathBuf> {
    let parts = path.components().filter_map(|c| match c {
        Component::Normal(part) => Some(part),
        _ => None,
    });
    let mut at = saves?.to_path_buf();
    at.extend(parts);
    Some(at)
}

/// What a script reads at `path`: its save under `saves`, else the file.
/// Relative to the script's resource container folder `rc` (and its
/// library, the folder above), names match without case: Kontakt's Chords
/// tool asks for `../Library Data/Midi Files/` and ships `MIDI Files/`.
#[cfg(test)]
fn read(
    saves: Option<&Path>,
    rc: Option<&str>,
    data: Option<&[PathBuf]>,
    path: &str,
) -> Option<Vec<u8>> {
    read_with_resources(saves, rc, data, None, None, path)
}

#[cfg(feature = "compat")]
fn read_from_resources(
    resources: &Mutex<kontra_format_kontakt::Resources>,
    norm: &str,
    path: &Path,
) -> Option<Vec<u8>> {
    let mut res = resources.lock().unwrap_or_else(PoisonError::into_inner);
    let trimmed = norm.trim_start_matches(['/', '.']);
    let leaf = path.file_name().and_then(|n| n.to_str());
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let is_midi = ext.eq_ignore_ascii_case("mid") || ext.eq_ignore_ascii_case("midi");
    let mut candidates = Vec::with_capacity(5);
    if !trimmed.is_empty() {
        candidates.push(trimmed.to_owned());
    }
    if let Some(name) = leaf {
        if is_midi {
            candidates.push(format!("midi/{name}"));
            candidates.push(format!("data/{name}"));
        } else {
            candidates.push(format!("data/{name}"));
            candidates.push(format!("midi/{name}"));
        }
        candidates.push(name.to_owned());
    }
    for cand in candidates {
        if let Some(bytes) = res.read(&cand) {
            return Some(bytes);
        }
    }
    None
}

fn read_with_resources(
    saves: Option<&Path>,
    rc: Option<&str>,
    data: Option<&[PathBuf]>,
    #[cfg(feature = "compat")] resources: Option<&Mutex<kontra_format_kontakt::Resources>>,
    #[cfg(not(feature = "compat"))] _resources: Option<&()>,
    missing: Option<&Mutex<Vec<String>>>,
    raw_path: &str,
) -> Option<Vec<u8>> {
    let norm = normalize_separators(raw_path);
    let path = nka(norm.as_ref())?;
    let rc_norm = rc.map(normalize_separators);
    let found = saved(saves, path)
        .and_then(|s| bounded(&s))
        .or_else(|| {
            if path.is_absolute() || data.is_none() {
                bounded(path)
            } else {
                None
            }
        })
        .or_else(|| read_data(data?, norm.as_ref()))
        .or_else(|| {
            let rc = Path::new(rc_norm.as_deref()?);
            let rest = path.strip_prefix(rc).ok()?.to_str()?;
            let library = rc.parent().unwrap_or(rc);
            let found =
                kontra_format::paths::resolve_case_insensitive_bounded(rc, library, rest, None)?;
            bounded(&found)
        });
    #[cfg(feature = "compat")]
    let found = found.or_else(|| read_from_resources(resources?, norm.as_ref(), path));
    if found.is_none()
        && let Some(log) = missing
    {
        record_missing(log, norm.as_ref());
    }
    found
}

/// The bytes of a regular file no larger than any resource a script loads
/// ([`kontra_format_kontakt::RESOURCE_LIMIT`]); nothing for a larger file,
/// a device or a pipe, so a script cannot make the host read without end.
pub(super) fn bounded(path: &Path) -> Option<Vec<u8>> {
    #[cfg(feature = "compat")]
    const LIMIT: u64 = kontra_format_kontakt::RESOURCE_LIMIT;
    #[cfg(not(feature = "compat"))]
    const LIMIT: u64 = 32 << 20;
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LIMIT).then_some(bytes)
}

/// Writes a save's values under `saves`; whether it could.
fn write(saves: Option<&Path>, reply: &FileReply) -> bool {
    let r = reply.request;
    let norm = normalize_separators(r.path.as_str());
    let Some(at) = nka(norm.as_ref()).and_then(|p| saved(saves, p)) else {
        return false;
    };
    let bytes = match (&reply.midi, r.midi) {
        (Some(smf), Some(_)) => kontra_engine::midi_file::write(smf),
        (_, Some(_)) => None,
        _ => Some(files::write(r.name.as_str(), r.kind, &reply.ints, &reply.texts).into_bytes()),
    };
    let made = at
        .parent()
        .is_some_and(|dir| std::fs::create_dir_all(dir).is_ok());
    made && bytes.is_some_and(|b| std::fs::write(at, b).is_ok())
}

impl Rack {
    /// Writes the saves that came back, and answers the parts' file
    /// requests: a load's values, read here, or room for a save's.
    pub(super) fn files(&mut self) {
        // Saves first: a load the same block asked for reads them. A save
        // goes back once written, for its script to hear how it went.
        while let Some((part, generation, mut reply)) = self.channels.filed.recv() {
            // A save of a part since replaced is not written: its values are
            // the old load's.
            let live = self.parts.get(part).and_then(Option::as_ref);
            let live = live.is_some_and(|p| p.script.generation == generation);
            if reply.request.save && reply.written.is_none() && live {
                if reply.request.path.as_str() == MIDI_DND_EXPORT_TAG {
                    if let Some(smf) = reply.midi.as_ref()
                        && let Some(bytes) = kontra_engine::midi_file::write(smf)
                    {
                        let dir = std::env::temp_dir().join("kontra-midi-export");
                        let raw = reply.request.name.as_str();
                        let file = if raw.trim().is_empty() {
                            let area = reply
                                .request
                                .midi
                                .map_or(0, |[_, _, area]| area)
                                .clamp(0, 512);
                            dir.join(format!(
                                "kontra-pid{}-part{part}-area{area}.mid",
                                std::process::id()
                            ))
                        } else {
                            dir.join(export_file_name(raw))
                        };
                        if std::fs::create_dir_all(&dir).is_ok()
                            && std::fs::write(&file, bytes).is_ok()
                        {
                            self.exported_midi.push_back(file);
                        }
                    }
                    continue;
                }
                reply.written = Some(write(self.saves.as_deref(), &reply));
                self.send(Command::File {
                    part,
                    generation,
                    reply,
                });
            }
        }
        while let Some((part, generation, request)) = self.channels.files.recv() {
            let live = self.parts.get_mut(part).and_then(Option::as_mut);
            let Some(p) = live.filter(|p| p.script.generation == generation) else {
                continue;
            };
            // fs_navigate: the file listed before or after the selector's,
            // picked as the player picks one, which runs its callback; at
            // either end the pick stays.
            if let Some(go) = request.navigate {
                let ext = kontra_ui_model::Files::of_type(go.files).extensions();
                let to = kontra_library::selector::step(request.path.as_str(), ext, go.next);
                let text = to.map_or(request.path, |p| Text::from_str_cut(&p.to_string_lossy()).0);
                self.send(Command::ControlText {
                    part,
                    generation,
                    ui_seq: 0,
                    slot: request.slot,
                    id: go.control,
                    cell: None,
                    text: Box::new(text),
                });
                continue;
            }
            // A detection reads the zone's own sample, not a named file.
            if let Some(job) = request.detect {
                let sample = (p.plan.as_ref())
                    .and_then(|plan| plan.zone_sample(job.zone))
                    .cloned();
                let detected = sample.and_then(|s| kontra_engine::detect_sample(&s, job.what));
                let reply = Box::new(FileReply {
                    request,
                    loaded: None,
                    ints: Vec::new(),
                    texts: Vec::new(),
                    written: None,
                    midi: None,
                    detected,
                });
                self.send(Command::File {
                    part,
                    generation,
                    reply,
                });
                continue;
            }
            // No path: the player picks the file in the editor first.
            if request.path.as_str().is_empty() {
                let names =
                    super::picks::names(self.saves.as_deref(), p.source.as_deref(), &request);
                self.picks.push_back(super::picks::Parked {
                    part,
                    generation,
                    request,
                    names,
                });
                continue;
            }
            let rc = (p.plan.as_ref())
                .and_then(|plan| plan.scripts.get(usize::from(request.slot)))
                .and_then(|s| s.rc_folder);
            let rc = rc.as_ref().map(Text::as_str);
            let data = data_folder(p.source.as_deref().or(p.path.as_deref()));
            #[cfg(feature = "compat")]
            let resources = p.script.resources.as_deref();
            #[cfg(not(feature = "compat"))]
            let resources = None;
            let reply = Box::new(answer_with_resources(
                self.saves.as_deref(),
                rc,
                data.as_deref(),
                resources,
                Some(&p.script.missing_files),
                request,
            ));
            // Only a load that read its file names a preset.
            if reply.loaded.is_some() {
                p.named.loaded(request.path.as_str());
            }
            self.send(Command::File {
                part,
                generation,
                reply,
            });
        }
    }
}

/// A load's values, filled from the file ([`read_with_resources`]), or a save's reserved room.
pub(super) fn answer(
    saves: Option<&Path>,
    rc: Option<&str>,
    data: Option<&[PathBuf]>,
    request: FileRequest,
) -> FileReply {
    answer_with_resources(saves, rc, data, None, None, request)
}

fn answer_with_resources(
    saves: Option<&Path>,
    rc: Option<&str>,
    data: Option<&[PathBuf]>,
    #[cfg(feature = "compat")] resources: Option<&Mutex<kontra_format_kontakt::Resources>>,
    #[cfg(not(feature = "compat"))] resources: Option<&()>,
    missing: Option<&Mutex<Vec<String>>>,
    request: FileRequest,
) -> FileReply {
    let len = request.len as usize;
    let text = request.kind == ArrayKind::Text;
    let (save, midi) = (request.save, request.midi.is_some());
    let mut reply = FileReply {
        request,
        loaded: None,
        ints: Vec::with_capacity(if save && !midi && !text { len } else { 0 }),
        texts: Vec::with_capacity(if save && !midi && text { len } else { 0 }),
        written: None,
        // A MIDI save's room: the engine copies its events in without
        // allocating on the audio thread.
        midi: (save && midi).then(|| kontra_engine::midi_file::Smf {
            events: Vec::with_capacity(len),
            division: 0,
            tracks: 0,
            area: kontra_engine::midi_file::Area::WHOLE,
        }),
        detected: None,
    };
    if request.save {
        return reply;
    }
    if request.midi.is_some() {
        let smf = read_with_resources(saves, rc, data, resources, missing, request.path.as_str())
            .and_then(|b| kontra_engine::midi_file::read(&b));
        reply.loaded = smf.as_ref().map(|_| (Vec::new(), Vec::new()));
        reply.midi = smf;
        return reply;
    }
    let mut ints = vec![0; if text { 0 } else { len }];
    let mut texts = vec![Text::EMPTY; if text { len } else { 0 }];
    let bytes = read_with_resources(saves, rc, data, resources, missing, request.path.as_str());
    let name = request.name.as_str();
    let filled =
        bytes.and_then(|b| files::fill(&b, name, (0, len), request.kind, &mut ints, &mut texts));
    reply.loaded = filled.map(|n| {
        ints.truncate(n);
        texts.truncate(n);
        (ints, texts)
    });
    reply
}

#[cfg(test)]
mod tests {
    /// Kontakt's Chords tool asks, from its container folder, for
    /// `../Library Data/Midi Files/…` and ships `MIDI Files/`: read without
    /// case, but only up to the container's library (an exact path reads
    /// as before).
    #[test]
    fn a_read_relative_to_the_container_folder_ignores_case() {
        let lib = std::env::temp_dir().join(format!("kontra-rc-read-{}", std::process::id()));
        let samples = lib.join("Chords/Samples");
        std::fs::create_dir_all(&samples).unwrap();
        std::fs::create_dir_all(lib.join("Chords/MIDI Files")).unwrap();
        std::fs::write(lib.join("Chords/MIDI Files/a.mid"), b"MThd").unwrap();
        std::fs::write(lib.join("B.mid"), b"MThd").unwrap();
        let rc = format!("{}/", samples.display());
        let asked = |rest: &str| super::read(None, Some(&rc), None, &format!("{rc}{rest}"));
        let found = asked("../Midi Files/a.mid");
        // The resolver itself, past the exact-path read a case-blind file
        // system (macOS, Windows) would answer.
        let above = kontra_format::paths::resolve_case_insensitive_bounded(
            &samples,
            &lib.join("Chords"),
            "../../b.mid",
            None,
        );
        let without = super::read(None, None, None, &format!("{rc}../Midi Files/a.mid"));
        let case_blind = lib.join("chords/midi files/a.mid").exists();
        let _ = std::fs::remove_dir_all(&lib);
        assert_eq!(found.as_deref(), Some(&b"MThd"[..]));
        assert_eq!(above, None);
        // Without a container folder only the exact path reads.
        assert!(case_blind || without.is_none());
    }

    /// `load_array(%x, 1)` reads the bundle's `Samples/Data/x.nka` (GGD kit
    /// locks and MIDI maps), and a user save under `saves` overrides it.
    #[test]
    fn a_mode_one_array_reads_the_library_data_folder() {
        let root = std::env::temp_dir().join(format!("kontra-data-read-{}", std::process::id()));
        let lib = root.join("Kit");
        std::fs::create_dir_all(lib.join("Samples/Data")).unwrap();
        std::fs::create_dir_all(lib.join("Instruments")).unwrap();
        std::fs::write(lib.join("Samples/Data/StoreKit.nka"), b"%StoreKit\n3\n4\n").unwrap();
        let data = super::data_folder(Some(&lib.join("Instruments/Kit.nki")));
        let saves = root.join("saves");
        assert_eq!(data.as_deref(), Some([lib.join("Samples/Data")].as_slice()));
        let nested = super::data_folders(&lib.join("Patches/Section/Kit.nki"), std::iter::empty());
        assert_eq!(nested, data);
        assert_eq!(
            super::read(None, None, data.as_deref(), "storekit.nka").as_deref(),
            Some(&b"%StoreKit\n3\n4\n"[..])
        );
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("StoreKit.nka"), b"%StoreKit\n7\n").unwrap();
        assert_eq!(
            super::read(Some(&saves), None, data.as_deref(), "StoreKit.nka").as_deref(),
            Some(&b"%StoreKit\n7\n"[..])
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn application_data_is_scoped_to_the_instruments_library() {
        use kontra_engine::files::Files as _;
        let root = std::env::temp_dir().join(format!("kontra-scoped-{}", std::process::id()));
        let base = root.join("Application Support");
        let local = root.join("Library Alpha");
        let installed = base.join("library alpha/dAtA");
        let sibling = base.join("Library Beta/Data");
        for dir in [
            &sibling,
            &installed,
            &local.join("Samples/Data"),
            &local.join("Data"),
        ] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let name = "Engine__Settings.nka";
        std::fs::write(sibling.join(name), b"wrong").unwrap();
        std::fs::write(installed.join(name), b"right").unwrap();
        std::fs::write(local.join("Data/Test.mid"), b"MThd").unwrap();
        let disk = super::DiskFiles {
            data: super::data_folders(
                &local.join("INSTRUMENTS/Section/Patch.nki"),
                std::iter::once(base),
            ),
            ..super::DiskFiles::default()
        };
        for path in [
            name,
            r"..\DATA\engine__settings.NKA",
            "Samples/Data/Engine__Settings.nka",
        ] {
            assert_eq!(disk.read(path).as_deref(), Some(b"right".as_slice()));
        }
        assert_eq!(
            disk.read("../Data/test.mid").as_deref(),
            Some(b"MThd".as_slice())
        );
        assert!(disk.missing_files().is_empty());
        std::fs::remove_file(installed.join(name)).unwrap();
        assert!(disk.read(name).is_none());
        assert_eq!(disk.missing_files(), [name]);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Windows backslash paths like `"Data\\mappings.nka"` normalize to `/`
    /// before path resolution so they load identically on Linux/macOS.
    #[test]
    fn windows_backslash_paths_normalize_before_lookup() {
        use kontra_engine::files::Files as _;

        let root = std::env::temp_dir().join(format!("kontra-win-slash-{}", std::process::id()));
        let lib = root.join("WinLib");
        std::fs::create_dir_all(lib.join("Data")).unwrap();
        std::fs::create_dir_all(lib.join("Instruments")).unwrap();
        std::fs::write(lib.join("Data/mappings.nka"), b"%mappings\n42\n").unwrap();

        let disk = super::DiskFiles {
            data: super::data_folder(Some(&lib.join("Instruments/Patch.nki"))),
            ..super::DiskFiles::default()
        };
        assert_eq!(
            disk.read("Data\\mappings.nka").as_deref(),
            Some(&b"%mappings\n42\n"[..])
        );
        assert!(
            disk.missing_files().is_empty(),
            "resolved backslash path must not be recorded as missing"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Failed `.nka`/`.mid` lookups are recorded deduplicated and bounded at
    /// [`super::MAX_MISSING_FILES`] so diagnostics report missing script files honestly.
    #[test]
    fn missing_disk_files_are_recorded_deduplicated_and_bounded() {
        use kontra_engine::files::Files as _;

        let disk = super::DiskFiles::default();
        assert!(disk.read("Data\\missing_a.nka").is_none());
        assert!(disk.read("Data/missing_a.nka").is_none());
        assert!(disk.read("midi\\groove.mid").is_none());
        // Non-array/MIDI extensions are ignored (not valid script file types).
        assert!(disk.read("secret.txt").is_none());
        assert_eq!(
            disk.missing_files(),
            vec!["Data/missing_a.nka", "midi/groove.mid"]
        );

        for i in 0..(super::MAX_MISSING_FILES + 10) {
            let _ = disk.read(&format!("extra_{i}.nka"));
        }
        assert_eq!(disk.missing_files().len(), super::MAX_MISSING_FILES);
    }

    /// When a `.nka`/`.mid` file is not loose in `Data/`, `DiskFiles` falls back
    /// to the instrument's resource container (`Resources/data/<name>`, `Resources/midi/<name>`).
    #[cfg(feature = "compat")]
    #[test]
    fn disk_files_falls_back_to_resources_container() {
        use kontra_engine::files::Files as _;
        use std::sync::{Arc, Mutex};

        let root = std::env::temp_dir().join(format!("kontra-nkr-fallback-{}", std::process::id()));
        let lib = root.join("ResLib");
        std::fs::create_dir_all(lib.join("Resources/data")).unwrap();
        std::fs::create_dir_all(lib.join("Resources/midi")).unwrap();
        std::fs::create_dir_all(lib.join("Instruments")).unwrap();
        let nki = lib.join("Instruments/Patch.nki");
        std::fs::write(&nki, b"").unwrap();
        std::fs::write(lib.join("Resources/data/scales.nka"), b"%scales\n1\n2\n").unwrap();
        std::fs::write(lib.join("Resources/midi/arp.mid"), b"MThd").unwrap();

        let resources = Arc::new(Mutex::new(kontra_format_kontakt::Resources::open(&nki)));
        let disk = super::DiskFiles {
            resources: Some(resources),
            ..super::DiskFiles::default()
        };
        assert_eq!(
            disk.read("Data\\scales.nka").as_deref(),
            Some(&b"%scales\n1\n2\n"[..])
        );
        assert_eq!(disk.read("arp.mid").as_deref(), Some(&b"MThd"[..]));
        assert!(disk.missing_files().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
