//! Loading an instrument file into a plan the engine plays: the format reads
//! it into the IR, prepare loads its samples, its script is compiled.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use kontra_engine::{Plan, ir};
#[cfg(feature = "compat")]
use kontra_format::FormatId;
use kontra_format::{EntryRef, FormatError, LoadCx, LoadOptions, Notes, Registry};
use kontra_prepare::prepare;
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

    fn insert(&self, key: K, val: Arc<V>) {
        let mut guard = self.0.lock().unwrap_or_else(PoisonError::into_inner);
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
    /// Per-compiled script slot metadata `(name, language, source)` for Editor Mode.
    pub script_meta: Vec<(String, String, String)>,
    pub lua_runtimes: Vec<(Arc<kontra_lua::RuntimeChannel>, String)>,
    pub lua_slot_samples: HashMap<(u32, u16), (PathBuf, u64)>,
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
static RECENT_READS: LruCache<ReadKey, ir::Instrument, 4> = LruCache::new();

#[must_use]
pub fn reads_translated() -> u64 {
    TRANSLATED.load(Ordering::Relaxed)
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

/// GGD Modern & Massive ships its Full Kit / Cymbal page setup with the
/// Show lines for the click-to-play Ride and Splash buttons commented out
/// (`{set_control_par(...)}`), leaving only their popout selectors visible.
/// Restore those three intended lines before compiling so clicking a ride or
/// splash cymbal previews it like the other drums.
#[cfg(feature = "compat")]
fn script_source_fixup(source: &str) -> std::borrow::Cow<'_, str> {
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
static RECENT_KSP: LruCache<KspKey, kontra_ksp::Script, 8> = LruCache::new();

#[cfg(feature = "compat")]
fn compile_ksp(
    source: &str,
    set: &[&str],
    view: &[(&str, kontra_ksp::ControlKind, &[i32])],
) -> Result<Arc<kontra_ksp::Script>, kontra_ksp::Error> {
    if let Some(hit) = RECENT_KSP.get_by(|(s, c, v)| {
        s == source
            && c.iter().map(String::as_str).eq(set.iter().copied())
            && v.iter()
                .map(|(n, k, p)| (n.as_str(), *k, p.as_slice()))
                .eq(view.iter().copied())
    }) {
        return Ok(hit);
    }
    COMPILES.fetch_add(1, Ordering::Relaxed);
    let script = Arc::new(kontra_ksp::compile_with_view(source, set, view)?);
    let key = (
        source.to_owned(),
        set.iter().map(|&c| c.to_owned()).collect(),
        view.iter()
            .map(|&(n, k, p)| (n.to_owned(), k, p.to_vec()))
            .collect(),
    );
    RECENT_KSP.insert(key, Arc::clone(&script));
    Ok(script)
}

/// Builds the plan for an instrument already read into the IR.
#[must_use]
pub fn build(instrument: ir::Instrument, rate: u32, store: &mut Store) -> Loaded {
    if let Some(progress) = store.progress() {
        progress.set_stage(kontra_protocol::LoadStage::Samples as u8);
    }
    let start = Instant::now();
    let files = kontra_stream::Files::new(instrument.samples.iter().map(|s| s.file.as_path()));
    let files_time = start.elapsed();
    let start = Instant::now();
    let (mut plan, mut diagnostics) = prepare(&instrument, rate, store, &|s| files.open(s));
    let prepare_time = start.elapsed();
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
    let mut script_meta = Vec::new();
    diagnostics.extend(instrument.diagnostics);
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

    // A native file may leave slots out: numbers that repeat are no slots.
    let mut slots: Vec<usize> = instrument.scripts.iter().map(|s| s.slot).collect();
    slots.sort_unstable();
    let numbered = slots.is_sorted_by(|a, b| a < b);
    for (n, script) in instrument.scripts.iter().enumerate() {
        let own = if numbered { script.slot } else { n };
        let (of, slot) = (instrument.script_places.get(n).copied()).unwrap_or((0, own));
        let place = (
            u8::try_from(of).unwrap_or(u8::MAX),
            u8::try_from(slot).unwrap_or(u8::MAX),
        );
        if script.dialect == ir::Dialect::Lua {
            COMPILES.fetch_add(1, Ordering::Relaxed);
            match kontra_lua::compile(&script.source, &lua_modules(script), &script.saved) {
                Ok(mut compiled) => {
                    let runtime = compiled.enable_runtime();
                    runtime.set_sample_rate(rate);
                    lua_runtimes.push((runtime, lua_script_dir(script)));
                    persist.push(crate::persist::Vars::lua(n, &compiled.ui));
                    pages.push(Some(std::mem::take(&mut compiled.ui)));
                    let slot = u8::try_from(plan.scripts.len()).unwrap_or(u8::MAX);
                    for k in instrument.knob_mods.iter().filter(|k| k.script == n) {
                        let found = kontra_engine::Foreign::controls(&compiled)
                            .iter()
                            .rposition(|c| *c == k.name);
                        if let Some(id) = found.and_then(|i| i32::try_from(i).ok()) {
                            plan.knob_mods.push(kontra_engine::KnobModPlan {
                                slot,
                                id,
                                source: k.source,
                                scale: k.scale,
                            });
                        } else {
                            diagnostics.push(ir::Diagnostic {
                                impact: ir::Impact::Audible,
                                feature: "script knob route to a missing control".into(),
                                detail: format!("{}: {}", script.name, k.name),
                            });
                        }
                    }
                    let mut planned = crate::script::lua_plan(compiled);
                    planned.midi_channel = script.midi_channel;
                    plan.scripts.push(planned);
                    plan.script_places.push(place);
                    script_meta.push((
                        if script.name.is_empty() {
                            format!("Slot {}", n + 1)
                        } else {
                            script.name.clone()
                        },
                        "Luau".to_owned(),
                        script.source.clone(),
                    ));
                    symbols.push(Box::default());
                    #[cfg(feature = "compat")]
                    faces.push(None);
                }
                Err(e) => diagnostics.push(ir::Diagnostic {
                    impact: ir::Impact::Broken,
                    feature: "script compile".into(),
                    detail: format!("{}: {e}", script.name),
                }),
            }
            continue;
        }
        #[cfg(feature = "compat")]
        {
            let scope = (script.player, script.container.clone());
            if origin.as_ref() != Some(&scope) {
                conditions.clear();
                origin = Some(scope);
            }
            let set: Vec<&str> = conditions.iter().map(String::as_str).collect();
            let view = crate::perf_view::find(&script.data).map(|(_, v)| v);
            let view: Vec<_> = view
                .iter()
                .flat_map(|v| &v.controls)
                .map(|c| (c.name.as_str(), c.kind, c.params.as_slice()))
                .collect();
            let source = script_source_fixup(&script.source);
            match compile_ksp(&source, &set, &view) {
                Ok(compiled) => {
                    conditions.clone_from(&compiled.conditions);
                    if !script.player && script.container.is_none() {
                        sys_conditions.clone_from(&conditions);
                    }
                    let mut planned = crate::script::plan(&compiled, &script.saved, &script.data);
                    planned.midi_channel = script.midi_channel;
                    planned.source_folder =
                        crate::script::source_folder(instrument.source_path.as_deref());
                    planned.library_folder =
                        crate::script::folder(instrument.library_path.as_deref());
                    if let Some(own) = &script.container {
                        planned.rc_folder = crate::script::folder(Some(own));
                    } else if script.source.contains("GET_FOLDER_RC_DIR") {
                        planned.rc_folder = instrument.source_path.as_deref().and_then(|p| {
                            crate::script::folder(
                                kontra_format_kontakt::Resources::open(p)
                                    .container_folder()
                                    .as_deref(),
                            )
                        });
                    }
                    planned.files = Some(Arc::new(crate::rack::DiskFiles::default()));
                    planned.factory_folder = *factory_folder.get_or_insert_with(|| {
                        factory_folder_of(kontra_library::kontakt::candidates())
                    });
                    planned.links = crate::script::links(&compiled, &script.links);
                    let absent = script
                        .links
                        .iter()
                        .filter(|l| crate::script::linked(&compiled, l).is_none())
                        .count();
                    let unranged = script.links.len() - planned.links.len() - absent;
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
                    plan.scripts.push(planned);
                    plan.script_places.push(place);
                    script_meta.push((
                        if script.name.is_empty() {
                            format!("Slot {}", n + 1)
                        } else {
                            script.name.clone()
                        },
                        "KSP".to_owned(),
                        source.into_owned(),
                    ));
                    symbols.push(compiled.symbols.clone().into_boxed_slice());
                    let start = Instant::now();
                    let mut face = crate::ui::Face::of(&compiled, &script.data);
                    face.player = script.player;
                    faces.push(Some(face));
                    faces_time += start.elapsed();
                    pages.push(None);
                    persist.push(crate::persist::Vars::of(n, &compiled));
                }
                Err(e) => diagnostics.push(ir::Diagnostic {
                    impact: ir::Impact::Broken,
                    feature: "script compile".into(),
                    detail: format!(
                        "{}: {} at `{}`",
                        script.name,
                        e.message,
                        line_at(&script.source, e.span.start as usize).trim()
                    ),
                }),
            }
        }
        #[cfg(not(feature = "compat"))]
        {
            diagnostics.push(ir::Diagnostic {
                impact: ir::Impact::Audible,
                feature: "KSP scripts require the `compat` feature".into(),
                detail: script.name.clone(),
            });
        }
    }
    #[cfg(feature = "compat")]
    {
        let declares = |part: &str| sys_conditions.iter().any(|c| c.eq_ignore_ascii_case(part));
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
        lua_runtimes,
        lua_slot_samples,
    }
}

fn lua_script_dir(script: &ir::Script) -> String {
    let Some((_, bytes)) = script.data.iter().find(|(name, _)| name == "__dir.lua") else {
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
    kontra_lua::sample_loads(&script.source, &lua_modules(script), saved)
        .into_iter()
        .map(|l| kontra_format_uvi::Swap {
            group: l.group,
            slot: l.slot,
            path: l.path,
            root: l.root,
        })
        .collect()
}

fn lua_modules(script: &ir::Script) -> Vec<(String, String)> {
    script
        .data
        .iter()
        .map(|(name, bytes)| (name.clone(), String::from_utf8_lossy(bytes).into_owned()))
        .collect()
}

#[cfg(feature = "compat")]
fn line_at(source: &str, at: usize) -> &str {
    let at = at.min(source.len());
    let start = source
        .get(..at)
        .and_then(|s| s.rfind('\n'))
        .map_or(0, |i| i + 1);
    let end = source
        .get(at..)
        .and_then(|s| s.find('\n'))
        .map_or(source.len(), |i| at + i);
    source.get(start..end).unwrap_or_default()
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
        let translated = super::reads_translated();
        assert_eq!(super::read(&path).unwrap(), first);
        assert_eq!(super::reads_translated(), translated);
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
