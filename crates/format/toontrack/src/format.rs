//! [`Toontrack`]: the [`Format`] that loads `.s20`, `.sd3p`, `.s3p`, `.s3m`,
//! `.ezd`, `.ezp`, `compoundpresetconf`, `mixpresetconf`, and `CombinedPresets`
//! presets with the SDX/EZX library (or libraries, for cross-library X-drums)
//! they name.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use kontra_format::io::SliceReader;
use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, Notes, ProtectionStatus,
    ScanEntry, ScanSink, scan_dir,
};
use kontra_ir as ir;

use crate::config::{self, Unknowns};
use crate::kit::{self, LibraryConf};
use crate::layout::{self, KitLayout};
use crate::library::{self, Library};
use crate::translate::{self, Sound};
use crate::{bank, stats, text};

/// Superior Drummer / EZdrummer presets, for [`kontra_format::Registry`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Toontrack;

impl Toontrack {
    pub const ID: FormatId = FormatId::Toontrack;
}

/// Preset extensions: SD2 projects, SD3 presets/projects/mixer presets, and
/// EZdrummer presets/projects.
pub const EXTENSIONS: &[&str] = &["s20", "sd3p", "s3p", "s3m", "ezd", "ezp"];

/// Whether `path` has a Toontrack preset extension.
#[must_use]
pub fn is_preset(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Whether `path` is a multi-preset container (`compoundpresetconf` or a file
/// inside a `CombinedPresets/<LIB_ID>/` folder).
#[must_use]
pub fn is_compound_file(path: &Path) -> bool {
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("compoundpresetconf"))
    {
        return true;
    }
    path.parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("CombinedPresets"))
}

/// Whether `path` is a `mixpresetconf` file.
#[must_use]
pub fn is_mix_preset_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("mixpresetconf"))
}

/// Where libraries are looked for beside a preset's own folders: each
/// root, its children and grandchildren (`…/Toontrack/Superior Drummer 3/SL-X`).
/// `KONTRA_TOONTRACK_PATH` (path list) comes first.
#[must_use]
pub fn library_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = std::env::var_os("KONTRA_TOONTRACK_PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    roots.push(PathBuf::from(r"C:\ProgramData\Toontrack"));
    roots.push(PathBuf::from("/Library/Application Support/Toontrack"));
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        roots.push(home.join(".wine/drive_c/ProgramData/Toontrack"));
    }
    roots
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    out.sort();
    out
}

fn names_library(dir: &Path, id: &str) -> bool {
    library::is_library(dir) && Library::open(dir).is_ok_and(|l| l.name.id.eq_ignore_ascii_case(id))
}

/// The folder of the library `id` (`SL-AVATAR`): a library among the
/// preset's ancestors (a project in the library's `SampleProjs`), their
/// children, or under `roots`.
#[must_use]
pub fn find_library(preset: &Path, id: &str, roots: &[PathBuf]) -> Option<PathBuf> {
    for a in preset.ancestors().skip(1).take(4) {
        if names_library(a, id) {
            return Some(a.to_path_buf());
        }
        if let Some(c) = children(a).into_iter().find(|c| names_library(c, id)) {
            return Some(c);
        }
    }
    for root in roots {
        for dir in std::iter::once(root.clone()).chain(children(root)) {
            if names_library(&dir, id) {
                return Some(dir);
            }
            if let Some(c) = children(&dir).into_iter().find(|c| names_library(c, id)) {
                return Some(c);
            }
        }
    }
    None
}

/// The folder this project's own machines keep SDX libraries in, searched
/// by [`installed_library`] after [`library_roots`].
const LOCAL_LIBRARIES: &str = "/data/main/Libraries/Superior Drummer";

/// The installed library `id` (`SL-Avatar`) that tests over real content
/// use: [`find_library`] over [`library_roots`] and the local library
/// folder. `None` when it is not installed (CI).
#[must_use]
pub fn installed_library(id: &str) -> Option<PathBuf> {
    let mut roots = library_roots();
    roots.push(PathBuf::from(LOCAL_LIBRARIES));
    find_library(Path::new(""), id, &roots)
}

/// Resolves a possibly virtual preset path (`<compound_file>/<preset_name>`)
/// into `(actual_file, optional_member_name)`.
fn split_virtual_path(path: &Path) -> (PathBuf, Option<String>) {
    if !path.is_file()
        && let Some(parent) = path.parent()
        && parent.is_file()
        && let Some(name) = path.file_name().and_then(|n| n.to_str())
    {
        return (parent.to_path_buf(), Some(name.to_owned()));
    }
    (path.to_path_buf(), None)
}

/// Infers a library ID for a preset that omits `HQ { soundlib ... }` (such as
/// `SL-Avatar/compoundpresetconf` or `CombinedPresets/SL-Avatar/Pack`).
fn infer_soundlib(file: &Path) -> Option<String> {
    let parent = file.parent()?;
    if let Ok(lib) = Library::open(parent) {
        return Some(lib.name.id);
    }
    if is_compound_file(file) {
        return parent
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned);
    }
    None
}

/// Parsed preset + resolved library directory + display name.
fn read_preset(
    path: &Path,
    roots: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Result<(config::Preset, Unknowns, PathBuf, String), FormatError> {
    let (file_path, virtual_member) = split_virtual_path(path);
    let member = virtual_member.or_else(|| overrides.get("preset").cloned());
    let bytes = std::fs::read(&file_path).map_err(|e| io_error(&file_path, e))?;
    let nodes = text::parse_bytes(&bytes)
        .map_err(|e| FormatError::malformed(&file_path, "toontrack preset", e.to_string()))?;
    let mut unknown = Unknowns::default();
    let (mut preset, display_name) = if member.is_some() || is_compound_file(&file_path) {
        let entries = config::compound_presets(&nodes, &mut unknown);
        let chosen = match &member {
            Some(want) => entries
                .into_iter()
                .find(|e| e.name.eq_ignore_ascii_case(want))
                .ok_or_else(|| {
                    FormatError::not_found(
                        path,
                        format!("preset '{want}' not found in {}", file_path.display()),
                    )
                })?,
            None => entries.into_iter().next().ok_or_else(|| {
                FormatError::malformed(&file_path, "toontrack preset", "contains no presets")
            })?,
        };
        (chosen.preset, chosen.name)
    } else {
        let stem = file_path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        (config::preset(&nodes, &mut unknown), stem)
    };
    if preset.soundlib.is_empty()
        && let Some(inferred) = infer_soundlib(&file_path)
    {
        preset.soundlib = inferred;
    }
    if preset.soundlib.is_empty() {
        return Err(FormatError::malformed(
            path,
            "toontrack preset",
            "names no soundlib",
        ));
    }
    kit::apply_overrides(&mut preset, overrides);
    let dir = find_library(&file_path, &preset.soundlib, roots).ok_or_else(|| {
        FormatError::not_found(
            path,
            format!("Toontrack library {} is not installed", preset.soundlib),
        )
    })?;
    if let Some(mix_name) = overrides.get("mix_preset")
        && let Ok(mix_bytes) = std::fs::read(dir.join("mixpresetconf"))
        && let Ok(mix_nodes) = text::parse_bytes(&mix_bytes)
    {
        let mut mix_unknown = Unknowns::default();
        if let Some(mp) = config::mix_presets(&mix_nodes, &mut mix_unknown)
            .into_iter()
            .find(|m| m.name.eq_ignore_ascii_case(mix_name))
        {
            config::apply_mix_preset(&mut preset, &mp.mixer);
        }
    }
    Ok((preset, unknown, dir, display_name))
}

/// Cached immutable library configs, bank indexes, and take headers, so
/// swapping a drum re-translates only the changed kit without re-scanning
/// `soundstats` or every `.obw` `oidx` table.
struct CachedLibrary {
    stamp: (Option<SystemTime>, u64, usize),
    conf: LibraryConf,
    sound: Sound,
    heads: Mutex<HashMap<(usize, u64, u64), bank::Head>>,
}

static LIBRARY_CACHE: LazyLock<Mutex<HashMap<PathBuf, Arc<CachedLibrary>>>> =
    LazyLock::new(Mutex::default);

fn library_stamp(dir: &Path) -> (Option<SystemTime>, u64, usize) {
    let (mtime, size) = library::soundstats_meta(dir).unwrap_or((None, 0));
    let bank_count = library::bank_sources(dir).len();
    (mtime, size, bank_count)
}

fn open_cached_library(dir: &Path) -> Result<Arc<CachedLibrary>, FormatError> {
    let stamp = library_stamp(dir);
    {
        let guard = LIBRARY_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hit) = guard.get(dir)
            && hit.stamp == stamp
        {
            return Ok(Arc::clone(hit));
        }
    }
    let lib = Library::open(dir).map_err(|e| io_error(dir, e))?;
    let conf = LibraryConf::read(&lib)
        .map_err(|e| FormatError::malformed(dir, "toontrack library config", e))?;
    let (stats_path, stats_text) = library::read_soundstats(dir).map_err(|e| io_error(dir, e))?;
    let stats = stats::parse(&String::from_utf8_lossy(&stats_text))
        .map_err(|e| FormatError::malformed(&stats_path, "soundstats", e.to_string()))?;
    let mut banks = Vec::new();
    for src in library::bank_sources(dir) {
        let f = File::open(&src.path).map_err(|e| io_error(&src.path, e))?;
        let mut b = match src.size {
            Some(len) => {
                let slice = SliceReader::new(&f, src.offset, len);
                bank::read(&slice)
            }
            None => bank::read(&f),
        }
        .map_err(|e| FormatError::malformed(&src.path, "toontrack bank", e.to_string()))?;
        if src.offset > 0 {
            for hit in &mut b.hits {
                for mt in &mut hit.mics {
                    for take in &mut mt.takes {
                        take.offset += src.offset;
                    }
                }
            }
        }
        banks.push((src.path, b));
    }
    let cached = Arc::new(CachedLibrary {
        stamp,
        conf,
        sound: Sound { stats, banks },
        heads: Mutex::new(HashMap::new()),
    });
    let mut guard = LIBRARY_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= 8 {
        guard.clear();
    }
    guard.insert(dir.to_path_buf(), Arc::clone(&cached));
    Ok(cached)
}

/// Cached immutable library configs, layout, and graphics index for fast
/// UI inspections and drum swaps without re-parsing text configs or walking
/// `GraphicsV3/` on disk.
struct CachedMeta {
    stamp: [(Option<SystemTime>, u64); 2],
    title: String,
    conf: LibraryConf,
    layout: Option<KitLayout>,
    graphics: Option<layout::GraphicsIndex>,
}

static META_CACHE: LazyLock<Mutex<HashMap<PathBuf, Arc<CachedMeta>>>> =
    LazyLock::new(Mutex::default);

fn file_stamp(path: &Path) -> (Option<SystemTime>, u64) {
    std::fs::metadata(path)
        .ok()
        .map_or((None, 0), |m| (m.modified().ok(), m.len()))
}

fn meta_stamp(dir: &Path) -> [(Option<SystemTime>, u64); 2] {
    let cfg = if dir.join("Configs").is_file() {
        file_stamp(&dir.join("Configs"))
    } else {
        file_stamp(&dir.join("uberconf"))
    };
    let gfx = [
        dir.join("GraphicsV3/KitLayout"),
        dir.join("GraphicsV3"),
        dir.join("GraphicsV2/KitLayout"),
        dir.join("GraphicsV2"),
        dir.join("Graphics/KitLayout"),
        dir.join("Graphics"),
    ]
    .into_iter()
    .find(|p| p.exists())
    .map_or((None, 0), |p| file_stamp(&p));
    [cfg, gfx]
}

fn open_cached_meta(dir: &Path) -> Result<Arc<CachedMeta>, FormatError> {
    let stamp = meta_stamp(dir);
    {
        let guard = META_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hit) = guard.get(dir)
            && hit.stamp == stamp
        {
            return Ok(Arc::clone(hit));
        }
    }
    let lib = Library::open(dir).map_err(|e| io_error(dir, e))?;
    let title = if lib.name.title.is_empty() {
        lib.name.id.clone()
    } else {
        lib.name.title.clone()
    };
    let conf = LibraryConf::read(&lib)
        .map_err(|e| FormatError::malformed(dir, "toontrack library config", e))?;
    let layout = layout::read_layout(dir);
    let graphics = layout::GraphicsIndex::scan(dir);
    let cached = Arc::new(CachedMeta {
        stamp,
        title,
        conf,
        layout,
        graphics,
    });
    let mut guard = META_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= 16 {
        guard.clear();
    }
    guard.insert(dir.to_path_buf(), Arc::clone(&cached));
    Ok(cached)
}

/// Returns the cached [`layout::GraphicsIndex`] for a Toontrack library folder
/// without re-walking `GraphicsV3/` on every kit view rebuild.
#[must_use]
pub fn cached_graphics(dir: &Path) -> Option<layout::GraphicsIndex> {
    if let Ok(meta) = open_cached_meta(dir) {
        return meta.graphics.clone();
    }
    layout::GraphicsIndex::scan(dir)
}

/// Resolves the primary library folder and any secondary X-drum library folders
/// referenced by the preset at `path`, without parsing library configs or
/// scanning graphics directories.
#[must_use]
pub fn resolve_library_dirs(
    path: &Path,
    roots: &[PathBuf],
) -> Option<(PathBuf, BTreeMap<String, PathBuf>)> {
    let (preset, _, dir, _) = read_preset(path, roots, &BTreeMap::new()).ok()?;
    let mut extras = BTreeMap::new();
    for b in &preset.boxes {
        if let Some(id) = &b.soundlib
            && !id.is_empty()
            && !id.eq_ignore_ascii_case(&preset.soundlib)
        {
            let key = id.to_ascii_lowercase();
            if !extras.contains_key(&key)
                && let Some(extra_dir) = find_library(path, id, roots)
            {
                extras.insert(key, extra_dir);
            }
        }
    }
    Some((dir, extras))
}

/// Everything a UI frontend needs to draw and edit a preset's kit view.
#[derive(Clone, Debug)]
pub struct KitView {
    pub library_dir: PathBuf,
    pub conf: LibraryConf,
    pub kit: kit::Kit,
    pub layout: Option<KitLayout>,
    /// Loaded X-drum / secondary SDX libraries `(dir, conf, layout, display_title)` keyed by lowercase library ID.
    pub extra_libraries: BTreeMap<String, (PathBuf, LibraryConf, Option<KitLayout>, String)>,
}

/// Reads the kit structure and `KitLayout` for `path` (with optional load-time
/// overrides), without touching `.obw` sound banks.
///
/// # Errors
/// Same as [`load`].
pub fn inspect_kit(
    path: &Path,
    roots: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Result<KitView, FormatError> {
    let (preset, unknown, dir, _) = read_preset(path, roots, overrides)?;
    let main_meta = open_cached_meta(&dir)?;
    let mut extra_storage: BTreeMap<String, (PathBuf, Arc<CachedMeta>)> = BTreeMap::new();
    for b in &preset.boxes {
        if let Some(id) = &b.soundlib
            && !id.is_empty()
            && !id.eq_ignore_ascii_case(&preset.soundlib)
            && !extra_storage.keys().any(|k| k.eq_ignore_ascii_case(id))
            && let Some(extra_dir) = find_library(path, id, roots)
            && let Ok(extra_meta) = open_cached_meta(&extra_dir)
        {
            extra_storage.insert(id.clone(), (extra_dir, extra_meta));
        }
    }
    let extra_refs: BTreeMap<String, &LibraryConf> = extra_storage
        .iter()
        .map(|(k, (_, meta))| (k.clone(), &meta.conf))
        .collect();
    let mut kit = kit::build_with_libraries(&main_meta.conf, &extra_refs, &preset);
    kit.unknown.0.extend(unknown.0);
    let extra_libraries = extra_storage
        .into_iter()
        .map(|(id, (edir, emeta))| {
            (
                id.to_ascii_lowercase(),
                (
                    edir,
                    emeta.conf.clone(),
                    emeta.layout.clone(),
                    emeta.title.clone(),
                ),
            )
        })
        .collect();
    Ok(KitView {
        library_dir: dir,
        conf: main_meta.conf.clone(),
        kit,
        layout: main_meta.layout.clone(),
        extra_libraries,
    })
}

/// Reads and translates the preset at `path`, its library found among
/// `roots` (see [`find_library`]); notes land in the instrument's diagnostics.
///
/// # Errors
/// The preset is unreadable or malformed, or its library is missing (the
/// error names the library).
pub fn load(path: &Path, roots: &[PathBuf]) -> Result<ir::Instrument, FormatError> {
    load_with_options(path, roots, &BTreeMap::new())
}

/// Builds a combined [`Sound`] when a preset pulls X-drums from one or more
/// secondary libraries, remapping each secondary library's bank & stats mic
/// names through its box's `micmap` / `mastermics`.
fn merge_sounds(
    main: &CachedLibrary,
    extras: &[(String, Arc<CachedLibrary>)],
    preset: &config::Preset,
) -> (Sound, Vec<(Arc<CachedLibrary>, usize)>) {
    let mut stats = main.sound.stats.clone();
    let mut banks = main.sound.banks.clone();
    let mut bank_owners: Vec<(Arc<CachedLibrary>, usize)> = Vec::new();
    for (lib_id, extra) in extras {
        let mut remap: BTreeMap<String, String> = BTreeMap::new();
        for b in &preset.boxes {
            if b.soundlib
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(lib_id))
            {
                remap.extend(kit::resolve_mic_remap(b, &main.conf.mics));
            }
        }
        let map_mic = |m: &str| -> String {
            if let Some(t) = remap.get(m) {
                return t.clone();
            }
            if let Some(base) = m.strip_suffix('R')
                && let Some(t) = remap.get(base)
            {
                return format!("{t}R");
            }
            m.to_owned()
        };
        for m in &extra.sound.stats.mics {
            let mapped = map_mic(m);
            if !stats.mics.contains(&mapped) {
                stats.mics.push(mapped);
            }
        }
        let col_map: Vec<usize> = extra
            .sound
            .stats
            .mics
            .iter()
            .map(|m| {
                let mapped = map_mic(m);
                stats.mics.iter().position(|x| x == &mapped).unwrap_or(0)
            })
            .collect();
        let total_mics = stats.mics.len();
        for layer in &mut stats.layers {
            for take in &mut layer.takes {
                if take.lengths.len() < total_mics {
                    take.lengths.resize(total_mics, 0);
                }
            }
        }
        for layer in &extra.sound.stats.layers {
            let mut merged = layer.clone();
            for take in &mut merged.takes {
                let mut lengths = vec![0u32; total_mics];
                for (src_col, &len) in take.lengths.iter().enumerate() {
                    if let Some(&dst_col) = col_map.get(src_col)
                        && let Some(slot) = lengths.get_mut(dst_col)
                    {
                        *slot = len;
                    }
                }
                take.lengths = lengths;
            }
            stats.layers.push(merged);
        }
        for (local_idx, (p, b)) in extra.sound.banks.iter().enumerate() {
            let mut remapped = b.clone();
            remapped.mics = remapped.mics.iter().map(|m| map_mic(m)).collect();
            banks.push((p.clone(), remapped));
            bank_owners.push((Arc::clone(extra), local_idx));
        }
    }
    (Sound { stats, banks }, bank_owners)
}

/// Like [`load`], applying load-time option `overrides` (`"drum.<Position>" -> "<code|>"`,
/// `"preset" -> "<name>"` for compound files, `"mix_preset" -> "<name>"`).
///
/// # Errors
/// Same as [`load`].
pub fn load_with_options(
    path: &Path,
    roots: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Result<ir::Instrument, FormatError> {
    let (preset, unknown, dir, display_name) = read_preset(path, roots, overrides)?;
    let cached = open_cached_library(&dir)?;
    let mut extras: Vec<(String, Arc<CachedLibrary>)> = Vec::new();
    let mut notes = Notes::default();
    for b in &preset.boxes {
        let Some(id) = &b.soundlib else {
            continue;
        };
        if id.is_empty()
            || id.eq_ignore_ascii_case(&preset.soundlib)
            || extras.iter().any(|(k, _)| k.eq_ignore_ascii_case(id))
        {
            continue;
        }
        match find_library(path, id, roots) {
            Some(extra_dir) => match open_cached_library(&extra_dir) {
                Ok(lib) => extras.push((id.clone(), lib)),
                Err(e) => notes.add(
                    ir::Impact::Broken,
                    "cross-library X-drum unreadable",
                    format!("{id}: {e}"),
                ),
            },
            None => notes.add(
                ir::Impact::Broken,
                "cross-library X-drum library not installed",
                id,
            ),
        }
    }

    let extra_confs: BTreeMap<String, &LibraryConf> =
        extras.iter().map(|(k, v)| (k.clone(), &v.conf)).collect();
    let mut kit = kit::build_with_libraries(&cached.conf, &extra_confs, &preset);
    kit.unknown.0.extend(unknown.0);

    let main_bank_count = cached.sound.banks.len();
    let (merged_sound, extra_owners);
    let sound_ref: &Sound = if extras.is_empty() {
        extra_owners = Vec::new();
        &cached.sound
    } else {
        let (s, owners) = merge_sounds(&cached, &extras, &preset);
        merged_sound = s;
        extra_owners = owners;
        &merged_sound
    };

    for (p, b) in &sound_ref.banks {
        if b.offset_mismatches > 0 {
            notes.add(
                ir::Impact::Latent,
                "bank offsets disagree with sizes",
                format!("{}: {}", p.display(), b.offset_mismatches),
            );
        }
    }
    let mut files: Vec<Option<File>> = (0..sound_ref.banks.len()).map(|_| None).collect();
    let mut head = |i: usize, t: &bank::Take| {
        let (owner, local_idx) = if i < main_bank_count {
            (&cached, i)
        } else {
            let (lib, idx) = extra_owners
                .get(i - main_bank_count)
                .ok_or_else(|| std::io::Error::other("no such bank"))?;
            (lib, *idx)
        };
        let key = (local_idx, t.offset, t.size);
        {
            let guard = owner.heads.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(&h) = guard.get(&key) {
                return Ok(h);
            }
        }
        let slot = files
            .get_mut(i)
            .ok_or_else(|| std::io::Error::other("no such bank"))?;
        let file = match slot {
            Some(f) => f,
            None => {
                let p = &sound_ref
                    .banks
                    .get(i)
                    .ok_or_else(|| std::io::Error::other("no such bank"))?
                    .0;
                slot.insert(File::open(p)?)
            }
        };
        let h = bank::head(file, t.offset, t.size)?;
        owner
            .heads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, h);
        Ok(h)
    };
    let mut inst = translate::translate(&kit, sound_ref, &mut head, &mut notes);
    inst.name = display_name;
    inst.source_path = Some(path.to_path_buf());
    inst.library_path = Some(dir);
    inst.diagnostics = notes.finish();
    Ok(inst)
}

fn io_error(path: &Path, e: std::io::Error) -> FormatError {
    if e.kind() == std::io::ErrorKind::NotFound {
        FormatError::not_found(path, e.to_string())
    } else {
        FormatError::io(path, e)
    }
}

fn looks_like_toontrack_text(head: &[u8]) -> bool {
    let text = kontra_format::head_text(head).trim_start();
    text.starts_with("#V ")
        || text.starts_with("#Version ")
        || text.starts_with("SAMPLER {")
        || text.starts_with("submenu ")
        || text.contains("\nversion 4")
        || text.contains("\ndrums {")
        || text.contains("\nmixer {")
}

impl Format for Toontrack {
    fn id(&self) -> FormatId {
        Self::ID
    }

    fn sniff(&self, path: &Path, head: &[u8]) -> Confidence {
        let looks = looks_like_toontrack_text(head);
        if is_preset(path) {
            return if looks {
                Confidence::Exact
            } else {
                Confidence::Extension
            };
        }
        if (is_compound_file(path) || is_mix_preset_file(path)) && looks {
            return Confidence::Exact;
        }
        Confidence::None
    }

    fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError> {
        scan_dir(root, out, |path, sink| {
            if is_preset(path) {
                sink.entry(ScanEntry {
                    format: Self::ID,
                    path: path.to_path_buf(),
                    name: path
                        .file_stem()
                        .map_or_else(String::new, |s| s.to_string_lossy().into_owned()),
                    protection: ProtectionStatus::Open,
                });
            } else if is_compound_file(path)
                && let Ok(bytes) = std::fs::read(path)
                && let Ok(nodes) = text::parse_bytes(&bytes)
            {
                let mut unknown = Unknowns::default();
                for entry in config::compound_presets(&nodes, &mut unknown) {
                    sink.entry(ScanEntry {
                        format: Self::ID,
                        path: path.join(&entry.name),
                        name: entry.name,
                        protection: ProtectionStatus::Open,
                    });
                }
            }
        })
    }

    fn load(&self, entry: &EntryRef, cx: &mut LoadCx<'_>) -> Result<ir::Instrument, FormatError> {
        let mut roots = cx.library_roots().to_vec();
        roots.extend(library_roots());
        let inst = load_with_options(&entry.full_path(), &roots, &cx.options.overrides)?;
        cx.diag.record_diagnostics(&inst.diagnostics);
        Ok(inst)
    }
}
