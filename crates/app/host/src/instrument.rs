//! Loading an instrument file into a plan the engine plays: the format reads
//! it into the IR, prepare loads its samples, its script is compiled.

use std::cell::Cell;
#[cfg(feature = "compat")]
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use kontra_engine::{Plan, ir};
#[cfg(feature = "compat")]
use kontra_format::FormatId;
use kontra_format::{EntryRef, FormatError, LoadCx, LoadOptions, Notes, Registry};
use kontra_prepare::prepare_with_summary;
use kontra_stream::Store;

use crate::Error;

/// Small thread-safe LRU cache backed by a linear scan (for small N).
struct LruCache<K, V, const N: usize>(Mutex<Vec<(K, Arc<V>)>>);

impl<K, V, const N: usize> LruCache<K, V, N> {
    const fn new() -> Self {
        Self(Mutex::new(Vec::new()))
    }

    fn get_by(&self, mut matches: impl FnMut(&K) -> bool) -> Option<Arc<V>> {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let at = guard.iter().position(|(k, _)| matches(k))?;
        let hit = guard.remove(at);
        let val = Arc::clone(&hit.1);
        guard.push(hit);
        Some(val)
    }

    fn insert(&self, key: K, val: Arc<V>)
    where
        K: PartialEq,
    {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = guard.iter().position(|(k, _)| k == &key) {
            guard.remove(at);
        }
        guard.push((key, val));
        if guard.len() > N {
            guard.remove(0);
        }
    }
}

/// Returns the process-wide [`Registry`] containing all built-in sampler formats.
#[must_use]
pub fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        #[cfg(feature = "compat")]
        kontra_format_kontakt::register_codecs();
        let mut reg = Registry::new();
        reg.register(kontra_format_native::Native)
            .register(kontra_format_sfz::Sfz)
            .register(kontra_format_decentsampler::DecentSampler)
            .register(kontra_format_hydrogen::Hydrogen)
            .register(kontra_format_sf2::Sf2);
        #[cfg(feature = "compat")]
        reg.register(kontra_format_toontrack::Toontrack)
            .register(kontra_format_ample::Ample)
            .register(kontra_format_uvi::Uvi)
            .register(kontra_format_kontakt::Kontakt);
        reg
    })
}

/// Wall time spent in the stages of building a plan.
#[derive(Clone, Copy, Debug, Default)]
pub struct BuildTimings {
    pub files: Duration,
    pub prepare: Duration,
    pub scripts: Duration,
    pub faces: Duration,
}

/// Compile and load status for one script slot of an instrument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptSlotStatus {
    pub slot: usize,
    pub name: String,
    pub dialect: String,
    pub compiled: bool,
    pub error: Option<String>,
    pub has_ui: bool,
}

/// Honest load summary counters for one instrument part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartLoadSummary {
    pub format: String,
    pub groups: usize,
    pub zones_translated: usize,
    pub zones_prepared: usize,
    pub zones_dormant: usize,
    pub unprepared_reasons: Vec<(String, usize)>,
    pub missing_samples: usize,
    pub perfview_slots: Vec<usize>,
}

/// A plan ready for [`kontra_engine::Engine::new`], and what did not carry over.
pub struct Loaded {
    pub timings: BuildTimings,
    pub name: String,
    pub plan: Plan,
    pub diagnostics: Vec<ir::Diagnostic>,
    #[cfg(feature = "compat")]
    pub faces: Vec<Option<crate::ui::Face>>,
    pub pages: Vec<Option<kontra_lua::Ui>>,
    pub persist: Vec<crate::persist::Vars>,
    pub symbols: Vec<Box<[Box<str>]>>,
    /// Live slots followed by failed imports available for repair. Editor metadata `(name, language, source)` for Editor Mode.
    pub script_meta: Vec<(String, String, String)>,
    pub(crate) script_contexts: Vec<ScriptContext>,
    #[cfg(feature = "compat")]
    pub(crate) base_pedal: kontra_engine::SustainPedal,
    /// Per-script-slot load & compile status (includes both compiled and failed slots).
    pub script_statuses: Vec<ScriptSlotStatus>,
    /// Honest load summary counters (groups, translated vs prepared zones, missing samples).
    pub load_summary: PartLoadSummary,
    /// Shared missing-file log populated by the script file provider during init/runtime.
    pub missing_files: Arc<Mutex<Vec<String>>>,
    /// Shared Kontakt resource container for `.nkr` array/MIDI fallback reads.
    #[cfg(feature = "compat")]
    pub resources: Option<Arc<Mutex<kontra_format_kontakt::Resources>>>,
    /// Instrument's declared preferred resource container filename, if any.
    pub preferred_container: Option<String>,
    pub lua_runtimes: Vec<(Arc<kontra_lua::RuntimeChannel>, String)>,
    pub lua_slot_samples: HashMap<(u32, u16), (PathBuf, u64)>,
    /// Per-group reload provenance captured before any runtime purge can evict
    /// resident zones from `plan`, so `purge_group(g, 0)` followed by
    /// `purge_group(g, 1)` can always wake the group back from disk.
    pub reload_dormant: HashMap<u32, kontra_engine::Dormant>,
}

pub fn read(path: &Path) -> Result<ir::Instrument, Error> {
    read_saved(path, &[], &[])
}

pub fn read_timed(path: &Path) -> Result<(ir::Instrument, Duration, Option<Duration>), Error> {
    let start = Instant::now();
    let (instrument, timings) = kontra_format::timing::collect(|| read(path));
    Ok((
        instrument?,
        timings.read.unwrap_or_else(|| start.elapsed()),
        timings.translate,
    ))
}

pub fn read_saved(
    path: &Path,
    saved: &[Vec<String>],
    known: &[PathBuf],
) -> Result<ir::Instrument, Error> {
    read_saved_with_options(path, saved, known, &BTreeMap::new())
}

pub fn read_saved_with_options(
    path: &Path,
    saved: &[Vec<String>],
    known: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Result<ir::Instrument, Error> {
    read_saved_with_roots(path, saved, known, &[], overrides)
}

pub fn read_saved_with_roots(
    path: &Path,
    saved: &[Vec<String>],
    known: &[PathBuf],
    roots: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Result<ir::Instrument, Error> {
    if let Some(user) = crate::presets::read(path) {
        let saved = if saved.is_empty() {
            &user.scripts
        } else {
            saved
        };
        // The preset's own load options, with the caller's over them.
        let mut options = user.load_overrides.clone();
        options.extend(overrides.iter().map(|(k, v)| (k.clone(), v.clone())));
        let mut out = read_saved_with_roots(&user.base, saved, known, roots, &options)?;
        for (script, saved) in out.scripts.iter_mut().zip(saved) {
            script.saved.clone_from(saved);
        }
        if let Some(name) = path.file_stem() {
            out.name = name.to_string_lossy().into_owned();
        }
        return Ok(out);
    }
    let Some(key) = read_key_with_roots(path, saved, known, roots, overrides) else {
        return read_file(path, saved, known, roots, overrides);
    };
    if let Some(hit) = recalled(&key) {
        return Ok(hit);
    }
    let out = read_file(path, saved, known, roots, overrides)?;
    remember(key, &out);
    Ok(out)
}

pub(crate) type ReadKey = (
    PathBuf,
    Option<std::time::SystemTime>,
    u64,
    Vec<Vec<String>>,
    Vec<PathBuf>,
    Vec<PathBuf>,
    BTreeMap<String, String>,
    u64,
);

static TRANSLATED: AtomicU64 = AtomicU64::new(0);
static RECENT_READS: LruCache<ReadKey, ir::Instrument, 8> = LruCache::new();

thread_local! {
    static THREAD_TRANSLATED: Cell<u64> = const { Cell::new(0) };
    static THREAD_COMPILES: Cell<u64> = const { Cell::new(0) };
}

#[must_use]
pub fn reads_translated() -> u64 {
    TRANSLATED.load(Ordering::Relaxed)
}

/// Number of instrument file translations performed on the calling thread.
/// Deterministic under parallel tests (unlike the process-wide [`reads_translated`]).
#[must_use]
pub fn thread_reads_translated() -> u64 {
    THREAD_TRANSLATED.with(Cell::get)
}

#[cfg(feature = "compat")]
pub(crate) fn read_key(path: &Path, saved: &[Vec<String>], known: &[PathBuf]) -> Option<ReadKey> {
    read_key_with_roots(path, saved, known, &[], &BTreeMap::new())
}

pub(crate) fn read_key_with_roots(
    path: &Path,
    saved: &[Vec<String>],
    known: &[PathBuf],
    roots: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Option<ReadKey> {
    let meta = path.ancestors().find_map(|p| std::fs::metadata(p).ok())?;
    // Rewriting a linked script in place does not change directory mtime.
    if meta.is_dir() && kontra_format_native::is_kontra_folder(path) {
        return None;
    }
    Some((
        path.to_owned(),
        meta.modified().ok(),
        meta.len(),
        saved.to_vec(),
        known.to_vec(),
        roots.to_vec(),
        overrides.clone(),
        kontra_format::moved_generation(),
    ))
}

pub(crate) fn recalled(key: &ReadKey) -> Option<ir::Instrument> {
    RECENT_READS.get_by(|k| k == key).map(|arc| (*arc).clone())
}

pub(crate) fn remember(key: ReadKey, instrument: &ir::Instrument) {
    TRANSLATED.fetch_add(1, Ordering::Relaxed);
    THREAD_TRANSLATED.with(|c| c.set(c.get() + 1));
    RECENT_READS.insert(key, Arc::new(instrument.clone()));
}

fn read_file(
    path: &Path,
    saved: &[Vec<String>],
    known: &[PathBuf],
    roots: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Result<ir::Instrument, Error> {
    #[cfg(not(feature = "compat"))]
    let _ = saved;
    #[cfg(feature = "compat")]
    if let Some((multi, slot)) = multi_slot(path) {
        let loaded = kontra_format_kontakt::multi_load(
            multi,
            Some(slot),
            &kontra_library::kontakt::candidates(),
        )?;
        let mut out = loaded
            .slots
            .into_iter()
            .next()
            .ok_or_else(|| Error::Multi(loaded.failed.join("; ")))?
            .instrument;
        for (script, saved) in out.scripts.iter_mut().zip(saved) {
            script.saved.clone_from(saved);
        }
        out.source_path = Some(path.to_owned());
        return Ok(out);
    }
    match registry()
        .sniff_file(path)
        .map_err(|e| FormatError::io(path, e))?
    {
        #[cfg(feature = "compat")]
        Some((fmt, _)) if fmt.id() == FormatId::Uvi => {
            let next = std::cell::Cell::new(0);
            let swaps = |script: &ir::Script| {
                let n = next.replace(next.get() + 1);
                script_swaps(script, saved.get(n).unwrap_or(&script.saved))
            };
            Ok(kontra_format_uvi::load_with(path, &swaps)?)
        }
        Some((fmt, _)) => {
            let mut notes = Notes::default();
            let options = LoadOptions {
                known_instruments: known.to_vec(),
                overrides: overrides.clone(),
            };
            let mut cx = LoadCx::new(&mut notes, &options).with_library_roots(roots.to_vec());
            Ok(fmt.load(&EntryRef::new(path), &mut cx)?)
        }
        None => {
            Err(FormatError::unsupported(path, "no registered format recognizes this file").into())
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub base: PathBuf,
    pub saved: Vec<Vec<String>>,
    pub effects: bool,
}

#[must_use]
pub fn sf2_slot(path: &Path) -> Option<(&Path, u16, u16)> {
    kontra_format_sf2::parse_slot(path)
}

#[cfg(feature = "compat")]
#[must_use]
pub fn multi_slot(path: &Path) -> Option<(&Path, u16)> {
    let multi = path
        .parent()
        .filter(|p| kontra_format_kontakt::is_multi(p))?;
    Some((multi, path.file_name()?.to_str()?.parse().ok()?))
}

#[cfg(not(feature = "compat"))]
#[must_use]
pub fn multi_slot(_path: &Path) -> Option<(&Path, u16)> {
    None
}

#[cfg(feature = "compat")]
pub fn multi_parts(path: &Path) -> Result<Vec<PathBuf>, Error> {
    let multi =
        kontra_format_kontakt::multi_load(path, None, &kontra_library::kontakt::candidates())?;
    Ok(multi
        .slots
        .iter()
        .map(|s| path.join(s.index.to_string()))
        .collect())
}

#[must_use]
pub fn is_preset(path: &Path) -> bool {
    #[cfg(feature = "compat")]
    {
        crate::presets::ours(path)
            || path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nksn"))
    }
    #[cfg(not(feature = "compat"))]
    {
        crate::presets::ours(path)
    }
}

#[must_use]
pub fn preset(path: &Path, known: &[PathBuf]) -> Option<Preset> {
    #[cfg(feature = "compat")]
    {
        let p = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("nksn"))
            .then(|| kontra_format_kontakt::preset(path, known).ok())??;
        Some(Preset {
            name: p.name,
            base: p.base,
            saved: p.saved,
            effects: p.effects,
        })
    }
    #[cfg(not(feature = "compat"))]
    {
        let _ = (path, known);
        None
    }
}

pub fn load(path: &Path, rate: u32, store: &mut Store) -> Result<Loaded, Error> {
    Ok(build(read(path)?, rate, store))
}

static COMPILES: AtomicU64 = AtomicU64::new(0);

#[must_use]
pub fn script_compiles() -> u64 {
    COMPILES.load(Ordering::Relaxed)
}

/// Number of script compilations performed on the calling thread.
/// Deterministic under parallel tests (unlike the process-wide [`script_compiles`]).
#[must_use]
pub fn thread_script_compiles() -> u64 {
    THREAD_COMPILES.with(Cell::get)
}

/// GGD Modern & Massive ships its Full Kit / Cymbal page setup with the
/// Show lines for the click-to-play Ride and Splash buttons commented out
/// (`{set_control_par(...)}`), leaving only their popout selectors visible.
/// Restore those three intended lines before compiling so clicking a ride or
/// splash cymbal previews it like the other drums.
#[cfg(feature = "compat")]
pub(crate) fn script_source_fixup(source: &str) -> std::borrow::Cow<'_, str> {
    const MARKERS: [(&str, &str); 2] = [
        (
            "{set_control_par(get_ui_id($KIT_RideButton),$CONTROL_PAR_HIDE,$SHOW)}",
            "set_control_par(get_ui_id($KIT_RideButton),$CONTROL_PAR_HIDE,$SHOW)",
        ),
        (
            "{set_control_par(get_ui_id($KIT_SplashButton),$CONTROL_PAR_HIDE,$SHOW)}",
            "set_control_par(get_ui_id($KIT_SplashButton),$CONTROL_PAR_HIDE,$SHOW)",
        ),
    ];
    if !MARKERS.iter().any(|(off, _)| source.contains(off)) {
        return std::borrow::Cow::Borrowed(source);
    }
    let mut fixed = source.to_owned();
    for (off, on) in MARKERS {
        fixed = fixed.replace(off, on);
    }
    std::borrow::Cow::Owned(fixed)
}

#[cfg(feature = "compat")]
type KspKey = (
    String,
    Vec<String>,
    Vec<(String, kontra_ksp::ControlKind, Vec<i32>)>,
);
#[cfg(feature = "compat")]
static RECENT_KSP: LruCache<KspKey, kontra_ksp::Script, 32> = LruCache::new();

#[cfg(feature = "compat")]
thread_local! {
    /// Small per-thread L1 mirror of [`RECENT_KSP`] (shares the same `Arc<Script>`).
    /// Avoids mutex contention on the loader thread and prevents parallel threads
    /// from evicting a thread's immediately reused script.
    static LOCAL_KSP: RefCell<Vec<(KspKey, Arc<kontra_ksp::Script>)>> = const { RefCell::new(Vec::new()) };
}

#[cfg(feature = "compat")]
fn ksp_key_matches(
    (s, c, v): &KspKey,
    source: &str,
    set: &[&str],
    view: &[(&str, kontra_ksp::ControlKind, &[i32])],
) -> bool {
    s == source
        && c.iter().map(String::as_str).eq(set.iter().copied())
        && v.iter()
            .map(|(n, k, p)| (n.as_str(), *k, p.as_slice()))
            .eq(view.iter().copied())
}

#[cfg(feature = "compat")]
fn insert_local_ksp(key: KspKey, script: Arc<kontra_ksp::Script>) {
    const LOCAL_CAP: usize = 4;
    LOCAL_KSP.with(|cache| {
        let mut guard = cache.borrow_mut();
        if let Some(at) = guard.iter().position(|(k, _)| k == &key) {
            guard.remove(at);
        }
        guard.push((key, script));
        if guard.len() > LOCAL_CAP {
            guard.remove(0);
        }
    });
}

#[cfg(feature = "compat")]
fn compile_ksp(
    source: &str,
    set: &[&str],
    view: &[(&str, kontra_ksp::ControlKind, &[i32])],
) -> Result<Arc<kontra_ksp::Script>, kontra_ksp::Error> {
    if let Some(hit) = LOCAL_KSP.with(|cache| {
        let mut guard = cache.borrow_mut();
        let at = guard
            .iter()
            .position(|(k, _)| ksp_key_matches(k, source, set, view))?;
        let hit = guard.remove(at);
        let val = Arc::clone(&hit.1);
        guard.push(hit);
        Some(val)
    }) {
        return Ok(hit);
    }
    if let Some(hit) = RECENT_KSP.get_by(|k| ksp_key_matches(k, source, set, view)) {
        return Ok(hit);
    }
    COMPILES.fetch_add(1, Ordering::Relaxed);
    THREAD_COMPILES.with(|c| c.set(c.get() + 1));
    let script = Arc::new(kontra_ksp::compile_with_view(source, set, view)?);
    let key = (
        source.to_owned(),
        set.iter().map(|&c| c.to_owned()).collect(),
        view.iter()
            .map(|&(n, k, p)| (n.to_owned(), k, p.to_vec()))
            .collect(),
    );
    RECENT_KSP.insert(key.clone(), Arc::clone(&script));
    insert_local_ksp(key, Arc::clone(&script));
    Ok(script)
}

/// Each script's (instrument of the chain, slot there); none if the file's
/// numbers do not tell the scripts apart, as when it leaves the slots out.
fn script_places(instrument: &ir::Instrument) -> Option<Vec<(u8, u8)>> {
    let given = &instrument.script_places;
    let places: Vec<(usize, usize)> = if given.is_empty() {
        instrument.scripts.iter().map(|s| (0, s.slot)).collect()
    } else {
        given.clone()
    };
    let places = (places.into_iter())
        .map(|(of, slot)| Some((u8::try_from(of).ok()?, u8::try_from(slot).ok()?)))
        .collect::<Option<Vec<_>>>()?;
    let distinct: std::collections::HashSet<_> = places.iter().collect();
    (places.len() == instrument.scripts.len() && distinct.len() == places.len()).then_some(places)
}

/// A failed import has no plan. Bind files before compilation so repairing it
/// gets the same library and project paths as a successful initial load.
#[cfg(feature = "compat")]
#[derive(Debug)]
struct KspFiles {
    source: Option<kontra_engine::Text>,
    library: Option<kontra_engine::Text>,
    resources: Option<kontra_engine::Text>,
    factory: Option<kontra_engine::Text>,
    files: Option<Arc<dyn kontra_engine::files::Files>>,
}

/// Keep the input that produced the currently running code distinct from
/// an uncompiled editor draft. A condition change must not activate a draft.
#[cfg(feature = "compat")]
#[derive(Clone, Debug)]
pub(crate) struct ActiveKsp {
    pub source: Arc<str>,
    pub conditions: Arc<[String]>,
}

/// Immutable inputs from the instrument IR, in compiled-slot order. Source
/// and persisted values come from the current draft and rack respectively.
#[derive(Debug)]
pub(crate) struct ScriptContext {
    pub index: usize,
    knob_mods: Vec<ir::KnobMod>,
    pub dialect: ir::Dialect,
    data: Vec<(String, Vec<u8>)>,
    pub midi_channel: Option<u8>,
    /// Which instrument of the chain it belongs to and its slot there, if the
    /// file tells.
    pub place: Option<(u8, u8)>,
    #[cfg(feature = "compat")]
    links: Vec<ir::CcLink>,
    #[cfg(feature = "compat")]
    pub scope: usize,
    #[cfg(feature = "compat")]
    pub system: bool,
    #[cfg(feature = "compat")]
    pub player: bool,
    #[cfg(feature = "compat")]
    pub container: Option<std::path::PathBuf>,
    #[cfg(feature = "compat")]
    pub active: Option<ActiveKsp>,
    pub error_line: u32,
    #[cfg(feature = "compat")]
    ksp_files: Option<Box<KspFiles>>,
}

/// Control IDs belong to an executable. Rebind by name after compilation,
/// in engine order (failed imports are editable after the live slots).
pub(crate) fn bind_knob_mods(
    contexts: &[ScriptContext],
    statuses: &[ScriptSlotStatus],
    scripts: &[kontra_engine::ScriptPlan],
    diagnostics: &mut Vec<ir::Diagnostic>,
) -> Vec<kontra_engine::KnobModPlan> {
    const FEATURE: &str = "unbound script knob route";
    let mut routes = Vec::new();
    if contexts.iter().all(|c| c.knob_mods.is_empty()) {
        return routes;
    }
    diagnostics.retain(|d| d.feature != FEATURE);
    for (i, context) in contexts.iter().enumerate() {
        let status = statuses.get(context.index);
        let target = scripts
            .get(i)
            .and_then(|script| script.executable.as_foreign());
        for route in &context.knob_mods {
            let reason = match (u8::try_from(i), target) {
                (Err(_), _) => "engine slot exceeds the routing limit",
                (_, None) if status.is_some_and(|s| !s.compiled) => "script did not compile",
                (_, None) => "script does not support named knob modulation",
                (Ok(slot), Some(machine)) => {
                    // The last declaration wins when names repeat.
                    if let Some(id) = machine
                        .controls()
                        .iter()
                        .rposition(|c| *c == route.name)
                        .and_then(|id| i32::try_from(id).ok())
                    {
                        routes.push(kontra_engine::KnobModPlan {
                            slot,
                            id,
                            source: route.source,
                            scale: route.scale,
                        });
                        continue;
                    }
                    "control not found"
                }
            };
            let slot = status.map_or(context.index, |s| s.slot);
            diagnostics.push(ir::Diagnostic {
                impact: ir::Impact::Audible,
                feature: FEATURE.into(),
                detail: format!(
                    "slot {} ({}): {} — {reason}",
                    slot + 1,
                    status.map_or("", |s| &s.name),
                    route.name
                ),
            });
        }
    }
    routes
}

pub(crate) struct PreparedLua {
    pub plan: kontra_engine::ScriptPlan,
    pub channel: Arc<kontra_lua::RuntimeChannel>,
    pub dir: String,
    pub ui: kontra_lua::Ui,
}

impl ScriptContext {
    pub fn empty(index: usize, dialect: ir::Dialect, midi_channel: Option<u8>) -> Self {
        Self {
            index,
            knob_mods: Vec::new(),
            dialect,
            midi_channel,
            place: None,
            data: Vec::new(),
            #[cfg(feature = "compat")]
            links: Vec::new(),
            #[cfg(feature = "compat")]
            scope: 0,
            #[cfg(feature = "compat")]
            system: true,
            #[cfg(feature = "compat")]
            player: false,
            #[cfg(feature = "compat")]
            container: None,
            #[cfg(feature = "compat")]
            active: None,
            error_line: 1,
            #[cfg(feature = "compat")]
            ksp_files: None,
        }
    }

    pub fn lua(&self, source: &str, saved: &[String], rate: u32) -> Result<PreparedLua, String> {
        COMPILES.fetch_add(1, Ordering::Relaxed);
        THREAD_COMPILES.with(|c| c.set(c.get() + 1));
        let mut compiled = kontra_lua::compile(source, &lua_modules(&self.data), saved)?;
        let channel = compiled.enable_runtime();
        channel.set_sample_rate(rate);
        let ui = std::mem::take(&mut compiled.ui);
        let mut plan = crate::script::lua_plan(compiled);
        plan.midi_channel = self.midi_channel;
        Ok(PreparedLua {
            plan,
            channel,
            ui,
            dir: lua_script_dir(&self.data),
        })
    }

    #[cfg(feature = "compat")]
    pub fn face(&self, script: &kontra_ksp::Script) -> crate::ui::Face {
        let mut face = crate::ui::Face::of(script, &self.data);
        face.player = self.player;
        face
    }

    #[cfg(feature = "compat")]
    pub fn ksp(
        &self,
        source: &str,
        saved: &[String],
        conditions: &[String],
    ) -> Result<(Arc<kontra_ksp::Script>, kontra_engine::ScriptPlan), kontra_ksp::Error> {
        let set: Vec<_> = conditions.iter().map(String::as_str).collect();
        let view = crate::perf_view::find(&self.data).map(|(_, v)| v);
        let view: Vec<_> = view
            .iter()
            .flat_map(|v| &v.controls)
            .map(|c| (c.name.as_str(), c.kind, c.params.as_slice()))
            .collect();
        let compiled = compile_ksp(source, &set, &view)?;
        let mut plan = crate::script::plan(&compiled, saved, &self.data);
        plan.links = crate::script::links(&compiled, &self.links);
        if let Some(binding) = self.ksp_files.as_deref() {
            plan.source_folder = binding.source;
            plan.library_folder = binding.library;
            plan.rc_folder = binding.resources;
            plan.factory_folder = binding.factory;
            plan.files.clone_from(&binding.files);
        }
        plan.midi_channel = self.midi_channel;
        Ok((compiled, plan))
    }
}

#[cfg(feature = "compat")]
pub(crate) fn apply_system_conditions(
    plan: &mut Plan,
    base_pedal: kontra_engine::SustainPedal,
    conditions: &[String],
) {
    plan.release_zones = kontra_engine::ReleaseZones::AtRelease;
    plan.sustain_pedal = base_pedal;
    plan.group_start = kontra_engine::GroupStart::System;
    let declares = |part: &str| conditions.iter().any(|c| c.eq_ignore_ascii_case(part));
    if declares("NO_SYS_SCRIPT_RLS_TRIG") {
        plan.release_zones = kontra_engine::ReleaseZones::WithNote;
    }
    if declares("NO_SYS_SCRIPT_PEDAL") {
        plan.sustain_pedal = kontra_engine::SustainPedal::ToScripts;
    }
    if declares("NO_SYS_SCRIPT_GROUP_START") {
        plan.group_start = kontra_engine::GroupStart::Scripted;
    }
}

/// Builds the plan for an instrument already read into the IR.
#[must_use]
pub fn build(instrument: ir::Instrument, rate: u32, store: &mut Store) -> Loaded {
    build_with_saves(instrument, rate, store, None)
}

pub(crate) fn build_with_saves(
    instrument: ir::Instrument,
    rate: u32,
    store: &mut Store,
    saves: Option<&Path>,
) -> Loaded {
    #[cfg(not(feature = "compat"))]
    let _ = saves;
    if let Some(progress) = store.progress() {
        progress.set_stage(kontra_protocol::LoadStage::Samples as u8);
    }
    let start = Instant::now();
    let files = kontra_stream::Files::new(instrument.samples.iter().map(|s| s.file.as_path()));
    let files_time = start.elapsed();
    let start = Instant::now();
    let (mut plan, mut diagnostics, preparation) =
        prepare_with_summary(&instrument, rate, store, &|s| files.open(s));
    let prepare_time = start.elapsed();
    let load_summary = summarize_load(&instrument, &plan, preparation);
    let mut reload_dormant = HashMap::new();
    for (g, group) in instrument.groups.iter().enumerate() {
        if group.zones.is_empty() {
            continue;
        }
        if let Ok(group_id) = u32::try_from(g) {
            reload_dormant.insert(
                group_id,
                kontra_prepare::dormant_of(&instrument, group, group_id),
            );
        }
    }
    if let Some(progress) = store.progress() {
        progress.set_stage(kontra_protocol::LoadStage::Scripts as u8);
    }
    let scripts_start = Instant::now();
    #[cfg(feature = "compat")]
    let (mut faces_time, mut faces) = (Duration::ZERO, Vec::new());
    #[cfg(not(feature = "compat"))]
    let faces_time = Duration::ZERO;
    let mut pages = Vec::new();
    let (mut persist, mut symbols, mut lua_runtimes) = (Vec::new(), Vec::new(), Vec::new());
    // Keep existing executable and editor slot numbers stable. A failed
    // import has no VM, but its source and resources must still be editable.
    let mut repairs = Vec::new();
    let mut script_meta = Vec::new();
    let mut script_contexts = Vec::new();
    let mut script_statuses = Vec::with_capacity(instrument.scripts.len());
    let missing_files = Arc::new(Mutex::new(Vec::<String>::new()));
    let preferred_container = instrument.preferred_container.clone();
    #[cfg(feature = "compat")]
    let resources = instrument.source_path.as_deref().map(|p| {
        Arc::new(Mutex::new(
            kontra_format_kontakt::Resources::open_preferring(p, preferred_container.as_deref()),
        ))
    });
    let places = script_places(&instrument);
    // Readers and preparation can report the same missing sample group.
    // Preserve differing counts, examples and severity, even in one directory.
    for diagnostic in instrument.diagnostics {
        if diagnostic.feature != "samples not found" || !diagnostics.contains(&diagnostic) {
            diagnostics.push(diagnostic);
        }
    }
    plan.knob_blends = instrument.knob_blends.clone();
    plan.knob_lfos = instrument.knob_lfos.clone();
    #[cfg(feature = "compat")]
    let mut factory_folder = None;
    #[cfg(feature = "compat")]
    let mut conditions = Vec::<String>::new();
    #[cfg(feature = "compat")]
    let mut sys_conditions = Vec::<String>::new();
    #[cfg(feature = "compat")]
    let mut origin: Option<(bool, Option<PathBuf>)> = None;

    #[cfg(feature = "compat")]
    let mut scope_start = 0;
    #[cfg(feature = "compat")]
    let mut scope_id = 0;
    #[cfg(feature = "compat")]
    let base_pedal = plan.sustain_pedal;
    // Source slots count bypassed and empty slots. A folded multi can contain
    // several independent slot namespaces, so keep rack order in that case.
    let distinct_slots = instrument
        .scripts
        .array_windows()
        .all(|[a, b]| a.slot < b.slot);
    let mut knob_mods = BTreeMap::<_, Vec<_>>::new();
    for route in instrument.knob_mods {
        if route.script < instrument.scripts.len() {
            knob_mods.entry(route.script).or_default().push(route);
        } else {
            diagnostics.push(ir::Diagnostic {
                impact: ir::Impact::Audible,
                feature: "script knob route to a missing script".into(),
                detail: format!("script index {}: {}", route.script, route.name),
            });
        }
    }
    let too_large = |s: &ir::Script| u8::try_from(s.slot).is_err();
    let stated = !instrument.script_places.is_empty() || instrument.scripts.iter().any(too_large);
    if places.is_none() && stated {
        diagnostics.push(ir::Diagnostic {
            impact: ir::Impact::Audible,
            feature: "script places".into(),
            detail: "missing, repeated or too large; the scripts are counted in order".into(),
        });
    }
    for (n, script) in instrument.scripts.into_iter().enumerate() {
        let slot_id = if distinct_slots { script.slot } else { n };
        let display_name = if script.name.is_empty() {
            format!("Slot {}", slot_id + 1)
        } else {
            script.name.clone()
        };
        let mut context = ScriptContext::empty(n, script.dialect, script.midi_channel);
        context.data = script.data;
        context.place = places.as_ref().and_then(|places| places.get(n).copied());
        context.knob_mods = knob_mods.remove(&n).unwrap_or_default();
        if script.dialect == ir::Dialect::Lua {
            match context.lua(&script.source, &script.saved, rate) {
                Ok(PreparedLua {
                    plan: planned,
                    ui,
                    channel,
                    dir,
                }) => {
                    let has_ui = !ui.widgets.is_empty()
                        || ui.performance
                        || ui.background.is_some()
                        || ui.colour.is_some();
                    lua_runtimes.push((channel, dir));
                    persist.push(crate::persist::Vars::lua(n, &ui));
                    pages.push(Some(ui));
                    plan.push_script(planned, context.place);
                    script_contexts.push(context);
                    script_meta.push((display_name.clone(), "Luau".to_owned(), script.source));
                    script_statuses.push(ScriptSlotStatus {
                        slot: slot_id,
                        name: display_name,
                        dialect: "Luau".to_owned(),
                        compiled: true,
                        error: None,
                        has_ui,
                    });
                    symbols.push(Box::default());
                    #[cfg(feature = "compat")]
                    faces.push(None);
                }
                Err(e) => {
                    repairs.push((
                        context,
                        (display_name.clone(), "Luau".to_owned(), script.source),
                    ));
                    let err_text = e.to_string();
                    diagnostics.push(ir::Diagnostic {
                        impact: ir::Impact::Broken,
                        feature: "script compile".into(),
                        detail: format!("slot {} ({display_name}): {err_text}", slot_id + 1),
                    });
                    script_statuses.push(ScriptSlotStatus {
                        slot: slot_id,
                        name: display_name,
                        dialect: "Luau".to_owned(),
                        compiled: false,
                        error: Some(err_text),
                        has_ui: false,
                    });
                }
            }
            continue;
        }
        #[cfg(feature = "compat")]
        {
            let scope = (script.player, script.container.clone());
            if origin.as_ref() != Some(&scope) {
                conditions.clear();
                if let Some((_, container)) = origin.take() {
                    crate::ui::Face::bind_native_pages(
                        &mut faces,
                        scope_start,
                        container.as_deref(),
                    );
                }
                origin = Some(scope);
                scope_start = faces.len();
                scope_id = n;
            }
            context.scope = scope_id;
            context.player = script.player;
            context.container.clone_from(&script.container);
            context.system = !script.player && script.container.is_none();
            context.links = script.links;
            let rc = if let Some(own) = &script.container {
                crate::script::folder(Some(own))
            } else if script.source.contains("GET_FOLDER_RC_DIR") {
                resources.as_ref().and_then(|res| {
                    let guard = res.lock().unwrap_or_else(PoisonError::into_inner);
                    crate::script::folder(guard.container_folder().as_deref())
                })
            } else {
                None
            };
            context.ksp_files = Some(Box::new(KspFiles {
                source: crate::script::source_folder(instrument.source_path.as_deref()),
                library: crate::script::folder(instrument.library_path.as_deref()),
                resources: rc,
                files: Some(Arc::new(crate::rack::DiskFiles {
                    saves: saves.map(Path::to_owned),
                    rc,
                    data: crate::rack::data_folder(instrument.source_path.as_deref()),
                    resources: resources.clone(),
                    missing: Arc::clone(&missing_files),
                })),
                factory: *factory_folder.get_or_insert_with(|| {
                    factory_folder_of(kontra_library::kontakt::candidates())
                }),
            }));
            let source = script_source_fixup(&script.source);
            match context.ksp(&source, &script.saved, &conditions) {
                Ok((compiled, planned)) => {
                    conditions = compiled.conditions.clone();
                    context.active = Some(ActiveKsp {
                        source: Arc::from(source.as_ref()),
                        conditions: Arc::from(conditions.as_slice()),
                    });
                    if !script.player && script.container.is_none() {
                        sys_conditions.clone_from(&conditions);
                    }
                    let absent = context
                        .links
                        .iter()
                        .filter(|l| crate::script::linked(&compiled, l).is_none())
                        .count();
                    let unranged = context.links.len() - planned.links.len() - absent;
                    for (count, impact, feature) in [
                        (
                            absent,
                            ir::Impact::Cosmetic,
                            "MIDI automation of a missing script control",
                        ),
                        (
                            unranged,
                            ir::Impact::Audible,
                            "MIDI automation of an unranged script control",
                        ),
                    ] {
                        if count > 0 {
                            diagnostics.push(ir::Diagnostic {
                                impact,
                                feature: feature.into(),
                                detail: script.name.clone(),
                            });
                        }
                    }
                    plan.push_script(planned, context.place);
                    script_meta.push((display_name.clone(), "KSP".to_owned(), source.into_owned()));
                    symbols.push(compiled.symbols.clone().into_boxed_slice());
                    let start = Instant::now();
                    let face = context.face(&compiled);
                    script_contexts.push(context);
                    let has_ui =
                        face.has_view() || face.has_native() || !compiled.controls.is_empty();
                    faces.push(Some(face));
                    faces_time += start.elapsed();
                    pages.push(None);
                    persist.push(crate::persist::Vars::of(n, &compiled));
                    script_statuses.push(ScriptSlotStatus {
                        slot: slot_id,
                        name: display_name,
                        dialect: "KSP".to_owned(),
                        compiled: true,
                        error: None,
                        has_ui,
                    });
                }
                Err(e) => {
                    context.error_line = e.line_column(&source).0 as u32;
                    let err_msg = ksp_failure(&source, &e);
                    repairs.push((
                        context,
                        (display_name.clone(), "KSP".to_owned(), source.into_owned()),
                    ));
                    diagnostics.push(ir::Diagnostic {
                        impact: ir::Impact::Broken,
                        feature: "script compile".into(),
                        detail: format!("slot {} ({display_name}): {err_msg}", slot_id + 1),
                    });
                    script_statuses.push(ScriptSlotStatus {
                        slot: slot_id,
                        name: display_name,
                        dialect: "KSP".to_owned(),
                        compiled: false,
                        error: Some(err_msg),
                        has_ui: false,
                    });
                }
            }
        }
        #[cfg(not(feature = "compat"))]
        {
            repairs.push((
                context,
                (display_name.clone(), "KSP".to_owned(), script.source),
            ));
            let err_msg = "KSP scripts require the `compat` feature".to_owned();
            diagnostics.push(ir::Diagnostic {
                impact: ir::Impact::Audible,
                feature: err_msg.clone(),
                detail: format!("slot {} ({display_name})", slot_id + 1),
            });
            script_statuses.push(ScriptSlotStatus {
                slot: slot_id,
                name: display_name,
                dialect: "KSP".to_owned(),
                compiled: false,
                error: Some(err_msg),
                has_ui: false,
            });
        }
    }
    #[cfg(feature = "compat")]
    {
        if let Some((_, container)) = origin {
            crate::ui::Face::bind_native_pages(&mut faces, scope_start, container.as_deref());
        }
        apply_system_conditions(&mut plan, base_pedal, &sys_conditions);
    }
    for (context, meta) in repairs {
        script_contexts.push(context);
        script_meta.push(meta);
    }
    plan.knob_mods = bind_knob_mods(
        &script_contexts,
        &script_statuses,
        &plan.scripts,
        &mut diagnostics,
    );
    let mut lua_slot_samples = HashMap::new();
    if !lua_runtimes.is_empty() {
        for (g, group) in instrument.groups.iter().enumerate() {
            let Ok(group_id) = u32::try_from(g) else {
                continue;
            };
            for z in &group.zones {
                if let Some(s) = instrument.samples.get(z.sample) {
                    lua_slot_samples
                        .entry((group_id, z.slot))
                        .or_insert_with(|| (s.file.clone(), s.offset));
                }
            }
        }
    }
    Loaded {
        timings: BuildTimings {
            files: files_time,
            prepare: prepare_time,
            scripts: scripts_start.elapsed().saturating_sub(faces_time),
            faces: faces_time,
        },
        name: instrument.name,
        plan,
        diagnostics,
        #[cfg(feature = "compat")]
        faces,
        pages,
        persist,
        symbols,
        script_meta,
        script_contexts,
        #[cfg(feature = "compat")]
        base_pedal,
        script_statuses,
        load_summary,
        missing_files,
        #[cfg(feature = "compat")]
        resources,
        preferred_container,
        lua_runtimes,
        lua_slot_samples,
        reload_dormant,
    }
}

fn summarize_load(
    instrument: &ir::Instrument,
    plan: &Plan,
    preparation: kontra_prepare::Preparation,
) -> PartLoadSummary {
    let groups = instrument.groups.len();
    let zones_translated: usize = instrument.groups.iter().map(|g| g.zones.len()).sum();
    let zones_prepared = plan.zones.len();
    let format = instrument
        .source_path
        .as_deref()
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .map(|ext| match ext.to_ascii_lowercase().as_str() {
            "nki" | "nkm" | "nkb" | "nksn" => "Kontakt",
            "ufs" | "uvip" | "uvim" | "m5p" => "UVI",
            "s20" | "sd3p" | "s3p" | "s3m" | "ezd" | "ezp" => "Toontrack",
            "sfz" => "SFZ",
            "sf2" | "sf2p" | "sf3" => "SF2",
            "dspreset" => "DecentSampler",
            "h2drumkit" => "Hydrogen",
            "kontra" => "KONTRA",
            _ => "Instrument",
        })
        .unwrap_or("Instrument")
        .to_owned();
    PartLoadSummary {
        format,
        groups,
        zones_translated,
        zones_prepared,
        zones_dormant: preparation.dormant,
        unprepared_reasons: preparation.failures,
        missing_samples: preparation.missing_samples,
        perfview_slots: Vec::new(),
    }
}

fn lua_script_dir(data: &[(String, Vec<u8>)]) -> String {
    let Some((_, bytes)) = data.iter().find(|(name, _)| name == "__dir.lua") else {
        return String::new();
    };
    let text = String::from_utf8_lossy(bytes);
    text.trim()
        .strip_prefix("return")
        .map(str::trim)
        .and_then(|s| s.strip_prefix('"')?.strip_suffix('"'))
        .map(|inner| inner.replace("\\\"", "\"").replace("\\\\", "\\"))
        .unwrap_or_default()
}

#[cfg(feature = "compat")]
fn script_swaps(script: &ir::Script, saved: &[String]) -> Vec<kontra_format_uvi::Swap> {
    kontra_lua::sample_loads(&script.source, &lua_modules(&script.data), saved)
        .into_iter()
        .map(|l| kontra_format_uvi::Swap {
            group: l.group,
            slot: l.slot,
            path: l.path,
            root: l.root,
        })
        .collect()
}

fn lua_modules(data: &[(String, Vec<u8>)]) -> Vec<(String, String)> {
    data.iter()
        .map(|(name, bytes)| (name.clone(), String::from_utf8_lossy(bytes).into_owned()))
        .collect()
}

#[cfg(feature = "compat")]
fn ksp_failure(source: &str, error: &kontra_ksp::Error) -> String {
    let (line, column) = error.line_column(source);
    let span = error.span.start as usize..error.span.end as usize;
    // Never attach the offending line. It can be a whole minified script.
    let token = match source.get(span.clone()) {
        Some("") if span.start == source.len() => "end of input".to_owned(),
        Some(t) if !t.is_empty() && t.len() <= 48 && !t.contains(['"', '\n', '\r', '/', '\\']) => {
            format!("token {t:?}")
        }
        _ => format!("bytes {}..{}", span.start, span.end),
    };
    format!(
        "{} failed at line {line}, byte column {column} ({token}) — {}",
        error.stage, error.message
    )
}

#[cfg(feature = "compat")]
fn factory_folder_of(candidates: Vec<PathBuf>) -> Option<kontra_engine::Text> {
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .and_then(|p| crate::script::folder(p.parent()))
}
#[cfg(test)]
mod tests {
    /// A native file quoting an SFZ tag stays native with SFZ registered.
    #[test]
    fn a_quoted_sfz_tag_does_not_take_a_native_file() {
        let (fmt, _) = super::registry()
            .sniff(
                std::path::Path::new("Piano.kontra"),
                b"name = \"<region>\"\nversion = 1\n",
            )
            .expect("native recognizes its extension");
        assert_eq!(fmt.id(), kontra_format::FormatId::Native);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn native_page_reads_only_exposed_controls_in_its_scope() {
        use super::ir::{Dialect, Instrument, Script};
        use kontra_stream::{Store, StoreConfig};
        let render = |publish: bool, other_player: bool, forward: bool| {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let table = Script {
                name: "Table".into(),
                slot: usize::from(forward),
                dialect: Dialect::Ksp,
                source: format!(
                    "on init\ndeclare ui_table %Palette[2](2,2,25)\n%Palette[1] := 13\nif ({} = 1)\nexpose_controls\nend if\nend on",
                    u8::from(publish)
                ),
                saved: vec![],
                data: vec![],
                links: vec![],
                container: None,
                player: other_player,
                midi_channel: None,
            };
            let page = Script {
                name: "Page".into(),
                slot: usize::from(!forward),
                player: false,
                source: "on init\nmake_perfview\nload_native_ui(\"main\")\nend on".into(),
                data: vec![
                    ("native_ui.entry".into(), b"main".to_vec()),
                    (
                        "native_ui/main.nui".into(),
                        br#"
                        local ui = require "native_ui"
                        local host = require "kontakt"
                        return function()
                            local tbl = host.connect_parameter("Palette")
                            return @ui.Text { text = tostring(tbl:value(1)) }
                            .on_tap_gesture(start = function() tbl:set_value(21, 1) end)
                        end
                    "#
                        .to_vec(),
                    ),
                ],
                ..table.clone()
            };
            let loaded = super::build(
                Instrument {
                    scripts: if forward {
                        vec![page, table]
                    } else {
                        vec![table, page]
                    },
                    ..Instrument::DEFAULT
                },
                48000,
                &mut store,
            );
            let mut engine =
                kontra_engine::Engine::new(std::sync::Arc::new(loaded.plan), store.client(), 48000);
            let mut view =
                crate::view::View::of(&loaded.faces, &loaded.pages, &engine, None).unwrap();
            let text = |view: &crate::view::View| {
                view.tree()
                    .widgets
                    .iter()
                    .find(|w| !w.hidden && !w.text.is_empty())
                    .unwrap()
                    .text
                    .clone()
            };
            assert!(
                view.tree().unsupported.is_empty(),
                "{:?}",
                view.tree().unsupported
            );
            let tap = view
                .tree()
                .widgets
                .iter()
                .position(|w| w.name.starts_with("native_ui tap"))
                .unwrap();
            let writes = view.tap_writes(tap, 1.).unwrap();
            if !publish || other_player {
                assert_eq!(text(&view), "0");
                assert!(writes.is_empty());
                return;
            }
            assert_eq!(text(&view), "13");
            let [(slot, id, cell, value)] = writes[..] else {
                panic!("{writes:?}")
            };
            assert_eq!((slot, cell, value), (u8::from(forward), 1, 21));
            for next in [value, 8] {
                engine.set_click(slot, id, [false; 3], cell);
                engine.set_control(slot, id, next);
                let mut frame = view.frame.take().unwrap();
                frame.fill(&engine);
                assert!(frame.is_whole());
                view.refresh(&loaded.faces, None, frame);
                assert_eq!(text(&view), next.to_string());
            }
        };
        for forward in [false, true] {
            render(true, false, forward);
            render(false, false, forward);
            render(true, true, forward);
        }
    }

    /// A slot's `SET_CONDITION` reaches the slots after it and Kontakt's own
    /// script after the last; a later `RESET_CONDITION` takes it back.
    #[cfg(feature = "compat")]
    #[test]
    fn the_system_script_reads_the_conditions_every_slot_leaves() {
        use kontra_engine::{ReleaseZones, SustainPedal};
        let ksp = |slot: usize, source: &str| super::ir::Script {
            name: format!("slot {slot}"),
            slot,
            dialect: super::ir::Dialect::Ksp,
            source: source.into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        };
        let set = "on init\nSET_CONDITION(NO_SYS_SCRIPT_PEDAL)\nSET_CONDITION(NO_SYS_SCRIPT_RLS_TRIG)\nSET_CONDITION(NO_SYS_SCRIPT_GROUP_START)\nend on";
        let reset = "on init\nRESET_CONDITION(NO_SYS_SCRIPT_PEDAL)\nRESET_CONDITION(NO_SYS_SCRIPT_GROUP_START)\nend on";
        let plan = |scripts| {
            let mut store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
            let instrument = super::ir::Instrument {
                scripts,
                ..super::ir::Instrument::DEFAULT
            };
            super::build(instrument, 48_000, &mut store).plan
        };
        let first = plan(vec![ksp(0, set), ksp(1, "on init\nend on")]);
        assert_eq!(first.sustain_pedal, SustainPedal::ToScripts);
        assert_eq!(first.release_zones, ReleaseZones::WithNote);
        assert_eq!(first.group_start, kontra_engine::GroupStart::Scripted);
        let undone = plan(vec![ksp(0, set), ksp(1, reset)]);
        assert_eq!(undone.sustain_pedal, SustainPedal::Holds);
        assert_eq!(undone.release_zones, ReleaseZones::WithNote);
        assert_eq!(undone.group_start, kontra_engine::GroupStart::System);
        // A folded multi player (its own container folder) keeps its
        // conditions: the synth after it holds the pedal as before.
        let mut player = ksp(0, set);
        player.container = Some("Tools/Chords/Samples".into());
        let folded = plan(vec![player.clone(), ksp(1, "on init\nend on")]);
        assert_eq!(folded.sustain_pedal, SustainPedal::Holds);
        assert_eq!(folded.release_zones, ReleaseZones::AtRelease);
        assert_eq!(folded.group_start, kontra_engine::GroupStart::System);
        // Even when the sounding instrument has no scripts of its own (or the player shares
        // `container: None` via `player: true`), player NO_SYS_SCRIPT_* conditions stay isolated (#1301).
        let player_only = plan(vec![player]);
        assert_eq!(player_only.sustain_pedal, SustainPedal::Holds);
        let mut same_lib_player = ksp(0, set);
        same_lib_player.player = true;
        let same_lib = plan(vec![same_lib_player, ksp(1, "on init\nend on")]);
        assert_eq!(same_lib.sustain_pedal, SustainPedal::Holds);
        assert_eq!(same_lib.release_zones, ReleaseZones::AtRelease);
        assert_eq!(same_lib.group_start, kontra_engine::GroupStart::System);
    }

    /// A second read of an unchanged file translates nothing; an edit to it
    /// reads the new file.
    #[test]
    fn a_reread_translates_only_what_changed() {
        let dir = std::env::temp_dir().join(format!("kontra-reread-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Reread.sfz");
        std::fs::write(&path, "<region> sample=a.wav lokey=60 hikey=60\n").unwrap();
        let zones =
            |i: &super::ir::Instrument| i.groups.iter().map(|g| g.zones.len()).sum::<usize>();
        let first = super::read(&path).unwrap();
        let translated = super::thread_reads_translated();
        assert_eq!(super::read(&path).unwrap(), first);
        assert_eq!(super::thread_reads_translated(), translated);
        std::fs::write(
            &path,
            "<region> sample=a.wav lokey=60 hikey=60\n<region> sample=b.wav lokey=61 hikey=61\n",
        )
        .unwrap();
        assert_eq!(zones(&super::read(&path).unwrap()), zones(&first) + 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(feature = "compat")]
    #[test]
    fn factory_folder_is_the_first_installed_executables_folder() {
        let dir = std::env::temp_dir().join(format!("kontra-factory-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Kontakt 8.exe");
        std::fs::write(&exe, b"").unwrap();
        let missing = dir.join("missing/Kontakt 7.exe");
        let found = super::factory_folder_of(vec![missing.clone(), exe]).unwrap();
        assert_eq!(
            found.as_str(),
            format!("{}/", dir.display()).replace('\\', "/")
        );
        assert!(super::factory_folder_of(vec![missing]).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(feature = "compat")]
    #[test]
    fn ggd_ride_and_splash_show_lines_are_restored() {
        let source = "on init\n\t{set_control_par(get_ui_id($KIT_SplashButton),$CONTROL_PAR_HIDE,$SHOW)}\n\t{set_control_par(get_ui_id($KIT_RideButton),$CONTROL_PAR_HIDE,$SHOW)}\nend on\n";
        let fixed = super::script_source_fixup(source);
        assert!(fixed.contains(
            "\n\tset_control_par(get_ui_id($KIT_SplashButton),$CONTROL_PAR_HIDE,$SHOW)\n"
        ));
        assert!(
            fixed.contains(
                "\n\tset_control_par(get_ui_id($KIT_RideButton),$CONTROL_PAR_HIDE,$SHOW)\n"
            )
        );
        assert!(!fixed.contains("{set_control_par"));
        // Unrelated scripts borrow the source untouched.
        let other = "on init\nend on\n";
        assert!(matches!(
            super::script_source_fixup(other),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    use std::path::Path;

    /// Augmented Orchestra's saved state picks each part's layers
    /// (`loadedLayer`): a project's state, not the program's, picks the
    /// samples the load pass puts on the oscillators.
    #[test]
    #[ignore = "requires local UVI Augmented Orchestra fixture via KONTRA_AUGMENTED_ORCHESTRA_UVIP"]
    fn a_projects_saved_state_picks_the_samples_a_program_loads() {
        let Some(raw) = std::env::var_os("KONTRA_AUGMENTED_ORCHESTRA_UVIP") else {
            eprintln!("skipped: set KONTRA_AUGMENTED_ORCHESTRA_UVIP to run local UVI preset test");
            return;
        };
        let path = Path::new(&raw);
        if !path.ancestors().any(Path::is_file) {
            eprintln!("skipped: no {}", path.display());
            return;
        }
        // Zones playing a sample of that articulation.
        let names = |i: &kontra_engine::ir::Instrument, of: &str| {
            let zones = i.groups.iter().flat_map(|g| &g.zones);
            zones
                .filter(|z| i.samples.get(z.sample).is_some_and(|s| s.name.contains(of)))
                .count()
        };
        let program = super::read(path).unwrap();
        let mut saved: Vec<Vec<String>> = program.scripts.iter().map(|s| s.saved.clone()).collect();
        let state = r#"__state={{{["loadedLayer"]="Strings Ensemble/Strings Ensemble Marcato M"},{["loadedLayer"]="Strings Ensemble/Strings Ensemble Marcato ST"}},{{["loadedLayer"]="Strings Ensemble/Strings Ensemble Marcato M"},{["loadedLayer"]="Strings Ensemble/Strings Ensemble Marcato ST"}}}"#;
        saved[0].push(state.to_owned());
        let project = super::read_saved(path, &saved, &[]).unwrap();
        let (b, m) = (names(&program, "Bartok"), names(&program, "Marcato"));
        let (b2, m2) = (names(&project, "Bartok"), names(&project, "Marcato"));
        println!("program: {b} Bartok, {m} Marcato; project: {b2} Bartok, {m2} Marcato");
        assert!(b > 0 && b2 < b && m2 > m, "{b}/{m} → {b2}/{m2}");
    }

    #[test]
    fn registry_recognizes_hydrogen_archives_and_loose_drumkit_xml() {
        let (fmt, conf) = super::registry()
            .sniff(
                std::path::Path::new("GMkit.h2drumkit"),
                &[0x1F, 0x8B, 0x08, 0x00],
            )
            .expect("hydrogen archive recognized");
        assert_eq!(fmt.id(), kontra_format::FormatId::Hydrogen);
        assert_eq!(conf, kontra_format::Confidence::Exact);

        let (fmt_xml, conf_xml) = super::registry()
            .sniff(
                std::path::Path::new("Kit/drumkit.xml"),
                b"<?xml version=\"1.0\"?><drumkit_info><name>Kit</name></drumkit_info>",
            )
            .expect("loose drumkit.xml recognized");
        assert_eq!(fmt_xml.id(), kontra_format::FormatId::Hydrogen);
        assert_eq!(conf_xml, kontra_format::Confidence::Exact);
    }
}
