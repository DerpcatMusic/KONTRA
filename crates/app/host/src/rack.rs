//! The rack (07-APP.md §4): up to [`MAX_PARTS`] parts, each one loaded
//! instrument and the engine playing it. [`Rack`] lives on the control
//! thread and builds engines there; [`RackAudio`] lives on the audio thread
//! and only renders. They share nothing but the protocol's rings and cells,
//! so no lock is reachable from audio.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use kontra_engine::{EffectRequest, Engine, Prepared};
pub use kontra_engine::{Event, HostNote, HostPattern, NoteExpression, Plan, RenderMode, ir};
pub use kontra_lua::nui::DragPhase as NuiDragPhase;
pub use kontra_protocol::Meters;
use kontra_protocol::{MAX_PARTS, MeterCells, Ring, StatCells, Stats};
pub use kontra_stream::{Store, StoreConfig, StreamStats};
use kontra_ui_model::UiModifiers;

pub use crate::instrument::{PartLoadSummary, ScriptSlotStatus};
use crate::persist::Capture;
use crate::view::Interfaces;
#[cfg(feature = "compat")]
pub(crate) use files::DiskFiles;
#[cfg(feature = "compat")]
pub(crate) use files::data_folder;
pub use files::user_saves;
/// Number of distinct script file misses retained for each part.
pub const MISSING_FILE_LIMIT: usize = files::MAX_MISSING_FILES;
pub use picks::Pick;

mod audio;
mod command;
mod edit_bridge;
mod files;
mod hold;
pub(crate) mod loader;
mod macros;
mod named;
mod native;
mod picks;
mod recall;
mod requests;
mod trim;

const TRIM_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(5);

/// Schedules `malloc_trim(0)` off the rack lock on a rate-limited background
/// worker thread so unloading/swapping instruments never stalls UI snapshot
/// refreshes or rack lock acquisition.
fn schedule_memory_trim() {
    use std::sync::{Condvar, LazyLock, Mutex, PoisonError};
    use std::time::Instant;

    struct TrimState {
        pending: bool,
        last_trim: Option<Instant>,
    }

    static WORKER: LazyLock<Arc<(Mutex<TrimState>, Condvar)>> = LazyLock::new(|| {
        let state = Arc::new((
            Mutex::new(TrimState {
                pending: false,
                last_trim: None,
            }),
            Condvar::new(),
        ));
        let worker_state = Arc::clone(&state);
        let _ = std::thread::Builder::new()
            .name("kontra-trim".into())
            .spawn(move || {
                let (lock, cv) = &*worker_state;
                loop {
                    let wait = {
                        let mut st = lock.lock().unwrap_or_else(PoisonError::into_inner);
                        while !st.pending {
                            st = cv.wait(st).unwrap_or_else(PoisonError::into_inner);
                        }
                        if let Some(last) = st.last_trim {
                            let elapsed = last.elapsed();
                            if elapsed < TRIM_COOLDOWN {
                                Some(TRIM_COOLDOWN - elapsed)
                            } else {
                                st.pending = false;
                                st.last_trim = Some(Instant::now());
                                None
                            }
                        } else {
                            st.pending = false;
                            st.last_trim = Some(Instant::now());
                            None
                        }
                    };
                    if let Some(rem) = wait {
                        let st = lock.lock().unwrap_or_else(PoisonError::into_inner);
                        let _ = cv.wait_timeout(st, rem);
                        continue;
                    }
                    trim::release_freed_memory();
                }
            });
        state
    });

    let (lock, cv) = &**WORKER;
    let mut st = lock.lock().unwrap_or_else(PoisonError::into_inner);
    if !st.pending {
        st.pending = true;
        cv.notify_one();
    }
}
pub use audio::RackAudio;
pub use command::Command;
pub use hold::{HOLD_STEPS, Hold};
pub use macros::{CcBinding, CcRoute, Control, MACROS, MAX_CC_ROUTES, MacroTarget, STEPS, Scale};

/// A part's attack delays as auto-align measured them, by velocity range.
pub type Delays = Vec<(u8, Option<f32>, Option<f32>)>;

/// Stereo outputs a rack renders: 16 stereo pairs (32 channels, matching
/// Kontakt's default multi-out layout and AU's 32-channel flat ceiling) while
/// up to [`MAX_PARTS`] (64) parts route across them.
pub const OUTPUTS: usize = 16;

/// One armed MIDI CC Learn control awaiting the next incoming MIDI CC.
#[derive(Clone, Debug)]
struct CcLearnTarget {
    part: usize,
    widget: String,
    cell: Option<usize>,
    min: f64,
    max: f64,
    steps: Vec<i32>,
}

/// Returns `(min, max, steps)` if `w` can be learned via MIDI CC (matching
/// Kontakt's automatable control set: knobs, sliders, value edits, menus,
/// switches, and `ui_xy` cursor axes — explicitly excluding `ui_button`).
fn cc_widget_span(
    w: &kontra_ui_model::Widget,
    cell: Option<usize>,
) -> Option<(f64, f64, Vec<i32>)> {
    use kontra_ui_model::Kind;
    if !w.automation.allowed {
        return None;
    }
    match &w.kind {
        Kind::Knob { range, .. } | Kind::Slider { range, .. } | Kind::ValueEdit { range, .. } => {
            Some((range.min, range.max, Vec::new()))
        }
        Kind::Menu { items } => {
            let values: Vec<i32> = items.iter().map(|i| i.value).collect();
            let (lo, hi) =
                (values.iter()).fold((i32::MAX, i32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
            (lo < hi).then_some((f64::from(lo), f64::from(hi), values))
        }
        Kind::Switch => Some((0.0, 1.0, Vec::new())),
        Kind::Xy { cursors, .. } => {
            let axes = ((*cursors).max(1) as usize) * 2;
            let idx = cell.unwrap_or(0);
            (idx < axes).then_some((0.0, 1.0, Vec::new()))
        }
        Kind::Button { .. } => None,
        _ => None,
    }
}

/// One program stored in a loaded `.nkb` instrument bank on a rack part.
#[derive(Clone, Debug)]
pub struct BankEntry {
    pub program: u8,
    pub name: String,
    pub instrument: Arc<ir::Instrument>,
    pub source_path: Option<PathBuf>,
}

/// An `.nkb` instrument bank attached to a rack part (up to 128 programs,
/// switched via MIDI Program Change `0xC0 | ch, program` or UI selector).
#[derive(Clone, Debug)]
pub struct Bank {
    pub active: u8,
    pub programs: BTreeMap<u8, BankEntry>,
}

impl Bank {
    /// Sorted list of `(program_number, name)` pairs for UI readout/selection.
    #[must_use]
    pub fn entries(&self) -> Vec<(u8, String)> {
        self.programs
            .values()
            .map(|e| (e.program, e.name.clone()))
            .collect()
    }
}

/// One output or Aux mixer strip decoded from a loaded `.nkm` multi.
#[derive(Clone, Debug, PartialEq)]
pub struct MultiOutputStrip {
    pub index: usize,
    pub name: String,
    pub channels: u16,
    /// `-1` on main output strips; 0-based aux index (`0..=3`) on aux strips.
    pub routing: i16,
    pub level: f32,
    pub fx: Vec<Option<ir::Effect>>,
}

/// Encodes Kontakt's 4-port × 16-channel MIDI port maps into a 64-entry
/// lookup table mapping incoming `(port * 16 + ch)` to logical port/channel `0..64`.
///
/// Kontakt `< 0x77` `.nkm` files store port-local `0..16` indices in each of the
/// 4 port maps (e.g. identity is `[0..16]` on all 4 ports), whereas `>= 0x77`
/// stores flat `0..64` logical channels. When ports `1..4` contain only `0..16`
/// entries, normalize each entry by adding `port * 16`.
#[cfg(feature = "compat")]
fn encode_midi_port_table(ports: &[Vec<u32>; 4]) -> [u8; 64] {
    let mut table: [u8; 64] = std::array::from_fn(|i| i as u8);
    let port_local = ports.get(1..).is_some_and(|rest| {
        let mut any = false;
        for chs in rest {
            for &v in chs.iter().take(16) {
                any = true;
                if v >= 16 {
                    return false;
                }
            }
        }
        any
    });
    for (port, channels) in ports.iter().enumerate() {
        for (ch, &mapped) in channels.iter().take(16).enumerate() {
            let src = port * 16 + ch;
            let normalized = if port_local {
                mapped.saturating_add((port as u32) * 16)
            } else {
                mapped
            };
            if let Some(slot) = table.get_mut(src)
                && let Ok(dst) = u8::try_from(normalized)
                && dst < 64
            {
                *slot = dst;
            }
        }
    }
    table
}

/// How a part sounds in the rack.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mix {
    /// Kontakt port/channel `1..=64` (A1..D16), or `0` for omni.
    pub channel: u8,
    /// Stereo output pair from 0.
    pub output: u8,
    /// Linear gain, and pan from -1 (left) to 1.
    pub gain: f32,
    pub pan: f32,
    /// Silenced by its own mute, or by another part's solo.
    pub silent: bool,
}

impl Mix {
    pub const DEFAULT: Self = Self {
        channel: 0,
        output: 0,
        gain: 1.0,
        pan: 0.0,
        silent: false,
    };
}

/// The channels between [`Rack`] and [`RackAudio`].
pub struct Channels {
    pub commands: Ring<Command>,
    pub retired: Ring<Box<Engine>>,
    pub captured: Ring<Box<Capture>>,
    pub recalled: Ring<Box<command::Recalling>>,
    pub requests: Ring<(usize, u64, EffectRequest)>,
    pub files: Ring<(usize, u64, kontra_engine::files::FileRequest)>,
    pub filed: Ring<(usize, u64, Box<kontra_engine::files::FileReply>)>,
    pub zones: requests::ZoneRings,
    pub unpurges: Ring<(usize, u64, kontra_engine::Unpurge)>,
    pub units: Ring<Box<Option<Prepared>>>,
    pub sounds: Ring<Box<Option<(usize, ir::Effect)>>>,
    pub typed: Ring<Box<kontra_engine::Text>>,
    pub looks: Ring<Box<crate::view::LookFrame>>,
    pub edit_frames: Ring<Box<kontra_engine::edit::EditFrame>>,
    pub retired_groups: Ring<Box<command::GroupSwap>>,
    pub retired_scripts: Ring<Box<command::ScriptSwap>>,
    pub retired_racks: Ring<Box<kontra_engine::EffectRack>>,
    /// Audio-thread MIDI Program Change notifications `(part, program)` for `.nkb` banks.
    pub program_changes: Ring<(usize, u8)>,
    /// Per-part lock-free flag telling `RackAudio` whether a part holds an `.nkb` bank.
    pub has_bank: [AtomicBool; MAX_PARTS],
    /// Per-part lock-free UVI Lua MIDI CC filter flags (`enable_*_as_cc`, active bit 3).
    pub lua_midi_flags: [Arc<AtomicU8>; MAX_PARTS],
    /// Lock-free flag armed by UI/control thread to capture the next incoming MIDI CC.
    pub cc_learn_armed: AtomicBool,
    /// Audio-thread MIDI CC Learn notifications `(cc, channel)` when armed.
    pub cc_learned: Ring<(u8, u8)>,
    pub meters: MeterCells,
    pub stats: StatCells,
    pub ui_epochs: [AtomicU64; MAX_PARTS],
    pub persist_epochs: [AtomicU64; MAX_PARTS],
    pub telemetry_epochs: [AtomicU64; MAX_PARTS],
    pub wake_tick: AtomicBool,
    /// Opt-in diagnostic flag gating audio-thread `Instant::now()` stage timing
    /// and click scanning (default `false` in production; perf audit P0-1).
    pub perf_profiling: AtomicBool,
    /// Whether the plugin editor / interfaces are currently visible (`Interfaces::Shown`).
    pub interfaces_shown: AtomicBool,
    /// Whether the Edit tab is open and actively needs `Command::ReadEdit` snapshots.
    pub edit_open: AtomicBool,
    /// Per-part lock-free flag set by the audio thread while audio or notes are active,
    /// allowing `pump_edit_frames` to refresh live FX GR meters without polling idle parts.
    pub part_audible: [AtomicBool; MAX_PARTS],
}

/// A loaded part as the control thread knows it.
pub struct Part {
    pub path: Option<PathBuf>,
    pub source: Option<PathBuf>,
    pub preferred_container: Option<String>,
    pub recall: kontra_engine::Recall,
    pub name: String,
    pub diagnostics: Vec<ir::Diagnostic>,
    #[cfg(feature = "compat")]
    pub faces: Vec<Option<crate::ui::Face>>,
    pub mix: Mix,
    pub solo: bool,
    pub mute: bool,
    /// Play only for the MIDI note length (force a click-free 0 release).
    pub note_length: bool,
    pub script: ScriptState,
    pub plan: Option<Arc<Plan>>,
    pub delays: Option<Delays>,
    pub view: Option<crate::view::View>,
    pub sounds: crate::sound::Sounds,
    pub mixer: crate::mixer::Mixer,
    pub slot_types: Vec<(ir::RackAt, u8, u16)>,
    pub slot_responses: Vec<(ir::RackAt, u8, String)>,
    pub load_overrides: BTreeMap<String, String>,
    pub modified: bool,
    pub named: named::Named,
    pub editor_state: crate::edit::PartEditorState,
}

impl Part {
    /// What the player and its scripts changed in its slots and mixer
    /// since it loaded, as a save or a restart puts them back.
    #[must_use]
    pub fn slots(&self) -> crate::state::LiveSlots {
        crate::state::LiveSlots {
            types: self.slot_types.clone(),
            responses: self.slot_responses.clone(),
            mixer: self.mixer.edits().to_vec(),
        }
    }

    /// Sorted, disjoint inclusive key ranges this part's zones play now.
    #[must_use]
    pub fn played_keys(&self) -> Vec<(u8, u8)> {
        let Some(plan) = self.plan.as_deref() else {
            return vec![(0, 127)];
        };
        let mut keys: Vec<(u8, u8)> = plan
            .zones
            .iter()
            .filter(|z| !z.keys.is_empty())
            .map(|z| (*z.keys.start(), (*z.keys.end()).min(127)))
            .collect();
        keys.sort_unstable();
        let mut out: Vec<(u8, u8)> = Vec::with_capacity(keys.len());
        for (lo, hi) in keys {
            match out.last_mut() {
                Some(last) if lo <= last.1.saturating_add(1) => last.1 = last.1.max(hi),
                _ => out.push((lo, hi)),
            }
        }
        out
    }

    /// Actionable user-facing items (`Broken` and `Audible` diagnostics, first line each).
    #[must_use]
    pub fn needs(&self) -> Vec<String> {
        let mut out = Vec::new();
        for d in self
            .diagnostics
            .iter()
            .filter(|d| matches!(d.impact, ir::Impact::Broken | ir::Impact::Audible))
        {
            let first = d.detail.lines().next().unwrap_or_default().trim();
            let line = if first.is_empty() {
                d.feature.clone()
            } else {
                format!("{}: {first}", d.feature)
            };
            if !out.contains(&line) {
                out.push(line);
            }
        }
        out
    }

    fn diagnostics_filtered(&self, part: usize, latent: bool) -> Vec<String> {
        self.diagnostics
            .iter()
            .filter(|d| (d.impact == ir::Impact::Latent) == latent)
            .map(|d| format_diagnostic(part, &self.name, d))
            .collect()
    }

    /// Diagnostics visible in the default Report view (excludes `Latent`).
    #[must_use]
    pub fn visible_diagnostics(&self, part: usize) -> Vec<String> {
        self.diagnostics_filtered(part, false)
    }

    /// Developer-only `Impact::Latent` diagnostics.
    #[must_use]
    pub fn latent_diagnostics(&self, part: usize) -> Vec<String> {
        self.diagnostics_filtered(part, true)
    }
}

fn format_diagnostic(part: usize, name: &str, d: &ir::Diagnostic) -> String {
    let tag = match d.impact {
        ir::Impact::Broken => "Broken",
        ir::Impact::Audible => "Audible",
        ir::Impact::Cosmetic => "Cosmetic",
        ir::Impact::Latent => "Latent",
    };
    if d.detail.is_empty() {
        format!("[{tag}] part {} ({name}): {}", part + 1, d.feature)
    } else {
        format!(
            "[{tag}] part {} ({name}): {}: {}",
            part + 1,
            d.feature,
            d.detail
        )
    }
}

/// What the rack keeps to save a part's scripts and report honest health telemetry.
#[derive(Default)]
pub struct ScriptState {
    // Prepared once on load. Recompiling a script must not re-open the source.
    tuning: Option<Box<kontra_engine::MicrotuningTable>>,
    direct_macros: BTreeMap<u16, f32>,
    // Only saved or explicitly edited levels take precedence over script init.
    level_overrides: Vec<bool>,
    pub vars: Vec<crate::persist::Vars>,
    pub loaded: Vec<Vec<String>>,
    pub slots: Vec<usize>,
    /// Per-compiled-script symbol tables (aligned with `plan.scripts`) for
    /// resolving unanswered parameter IDs to human-readable names.
    pub(crate) symbols: Vec<Box<[Box<str>]>>,
    /// Per-script-slot load & compile status (includes both compiled and failed scripts).
    pub statuses: Vec<ScriptSlotStatus>,
    /// Honest load summary counters (format, groups, translated vs prepared zones, missing samples).
    pub load_summary: Option<PartLoadSummary>,
    /// Latest runtime VM faults per compiled script slot `(slot, name, faults)`.
    pub runtime_faults: Vec<(usize, String, kontra_engine::Faults)>,
    /// Latest bounded snapshot of observed unhandled actions and parameter gaps.
    pub(crate) runtime_gaps: kontra_engine::RuntimeGapSnapshot,
    /// Deduplicated missing `.nka`/`.mid` file lookups recorded during script execution.
    pub missing_files: Arc<std::sync::Mutex<Vec<String>>>,
    /// Shared Kontakt resource container for off-RT `.nkr` array/MIDI fallback reads.
    #[cfg(feature = "compat")]
    pub(crate) resources: Option<Arc<std::sync::Mutex<kontra_format_kontakt::Resources>>>,
    /// Pre-allocated fault-polling frame for scripted parts that have no UI [`crate::view::View`].
    faults_frame: Option<Box<crate::view::LookFrame>>,
    generation: u64,
    latest: Option<Box<Capture>>,
    spare: Option<Box<Capture>>,
    asked: bool,
    look_needed: bool,
    telemetry_needed: bool,
    play_follow_up: bool,
    ui_epoch_seen: u64,
    telemetry_epoch_seen: u64,
    capture_needed: bool,
    persist_epoch_seen: u64,
}

/// The imported rows use source order. Editor-authored slots have no source
/// row and receive stable identities above the highest imported slot number.
pub(super) fn authored_slot(statuses: &[ScriptSlotStatus], imports: usize, index: usize) -> usize {
    statuses
        .iter()
        .take(imports)
        .map(|s| s.slot.saturating_add(1))
        .max()
        .unwrap_or(0)
        .saturating_add(index.saturating_sub(imports))
}

fn compiled_slot_names(script: &ScriptState) -> Vec<(usize, String)> {
    script
        .vars
        .iter()
        .map(|v| {
            let n = script.slots.len();
            if v.script < n
                && let Some(s) = script.statuses.get(v.script)
            {
                return (s.slot, s.name.clone());
            }
            let slot = authored_slot(&script.statuses, n, v.script);
            (slot, format!("Slot {}", slot + 1))
        })
        .collect()
}

fn compiled_slot_info(
    compiled: &[(usize, String)],
    slots: &[usize],
    vm_slot: usize,
) -> (usize, String) {
    compiled.get(vm_slot).cloned().unwrap_or_else(|| {
        let slot = slots.get(vm_slot).copied().unwrap_or(vm_slot);
        (slot, format!("Slot {}", slot + 1))
    })
}

fn format_slot_label(slot: usize, name: &str) -> String {
    let default_name = format!("Slot {}", slot + 1);
    if name.is_empty() || name == default_name {
        format!("slot {}", slot + 1)
    } else {
        format!("slot {} ({name})", slot + 1)
    }
}

fn resolve_par_name(par_id: i32, script: Option<u8>, symbols: &[Box<[Box<str>]>]) -> String {
    #[cfg(feature = "compat")]
    if let Some(idx) = par_id
        .checked_sub(kontra_ksp::SYMBOL_BASE)
        .and_then(|d| usize::try_from(d).ok())
    {
        if let Some(table) = script.and_then(|s| symbols.get(usize::from(s)))
            && let Some(name) = table.get(idx)
            && !name.is_empty()
        {
            return name.to_string();
        }
        for table in symbols {
            if let Some(name) = table.get(idx)
                && name.to_ascii_uppercase().starts_with("$ENGINE_PAR_")
            {
                return name.to_string();
            }
        }
        for table in symbols {
            if let Some(name) = table.get(idx)
                && !name.is_empty()
            {
                return name.to_string();
            }
        }
    }
    let _ = (script, symbols);
    format!("par#{par_id}")
}

fn format_runtime_gaps(script: &ScriptState) -> Vec<String> {
    let snap = &script.runtime_gaps;
    if snap.is_empty() {
        return Vec::new();
    }
    let compiled = compiled_slot_names(script);
    let mut out = Vec::new();

    let mut actions = snap.unhandled_actions().to_vec();
    actions.sort_by_key(|g| (std::cmp::Reverse(g.calls), g.action.id()));
    for g in actions {
        let mut matched: Vec<(usize, String)> = Vec::new();
        let mut mask = g.slot_mask;
        while mask != 0 {
            let vm_slot = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            matched.push(compiled_slot_info(&compiled, &script.slots, vm_slot));
        }
        matched.sort_by_key(|(slot, _)| *slot);
        let prefix = match matched.as_slice() {
            [] => String::new(),
            [(slot, name)] => format!("{}: ", format_slot_label(*slot, name)),
            many => {
                let ids: Vec<String> = many.iter().map(|(s, _)| (s + 1).to_string()).collect();
                format!("slots {}: ", ids.join(", "))
            }
        };
        out.push(format!(
            "{prefix}unhandled script action {:?} ({}×)",
            g.action, g.calls
        ));
    }
    if snap.unhandled_actions_omitted_kinds > 0 {
        out.push(format!(
            "omitted {} additional unhandled script action kind(s) ({}×; {}-entry limit)",
            snap.unhandled_actions_omitted_kinds,
            snap.unhandled_actions_omitted_calls,
            kontra_engine::MAX_RUNTIME_GAP_ACTIONS,
        ));
    }

    let mut pars = snap.par_gaps().to_vec();
    pars.sort_by_key(|g| (g.kind, std::cmp::Reverse(g.calls), g.script, g.address));
    for g in pars {
        let prefix = g.script.map_or_else(String::new, |vm_slot| {
            let (slot, name) = compiled_slot_info(&compiled, &script.slots, usize::from(vm_slot));
            format!("{}: ", format_slot_label(slot, &name))
        });
        let par_name = resolve_par_name(g.address[0], g.script, &script.symbols);
        let [_, group, slot, generic] = g.address;
        match g.kind {
            kontra_engine::ParGapKind::Unanswered => out.push(format!(
                "{prefix}unanswered engine parameter {par_name} (group={group}, slot={slot}, generic={generic}) ({}×)",
                g.calls
            )),
            kontra_engine::ParGapKind::HeldOnly => out.push(format!(
                "{prefix}held-only engine parameter {par_name} (group={group}, slot={slot}, generic={generic}) ({}×, stored without DSP effect)",
                g.calls
            )),
        }
    }
    if snap.par_gaps_overflow_calls > 0 {
        out.push(format!(
            "omitted {} additional engine parameter gap call(s) ({}-entry limit)",
            snap.par_gaps_overflow_calls,
            kontra_engine::MAX_RUNTIME_GAP_PARS,
        ));
    }

    out
}

pub(crate) fn update_runtime_faults(
    script: &mut ScriptState,
    latest: &[Option<kontra_engine::Faults>],
) {
    let compiled = compiled_slot_names(script);
    script.runtime_faults.clear();
    for (i, faults) in latest.iter().enumerate() {
        let Some(faults) = *faults else {
            continue;
        };
        let (slot, name) = compiled_slot_info(&compiled, &script.slots, i);
        script.runtime_faults.push((slot, name, faults));
    }
}

/// Every freshly constructed Luau machine sees its rack slot once, including
/// siblings rebuilt by undo, A/B or a structural edit.
fn notify_slot_load(engine: &mut Engine, part: usize, script: &mut ScriptState) {
    let script_count = engine.plan().scripts.len();
    for script_slot in 0..script_count {
        if let Ok(s) = u8::try_from(script_slot)
            && engine
                .plan()
                .scripts
                .get(script_slot)
                .is_some_and(kontra_engine::ScriptPlan::is_foreign)
        {
            engine.set_widget(
                s,
                kontra_lua::LOAD_INTO_SLOT_WIDGET,
                (part + 1) as f64,
                None,
            );
            script.look_needed = true;
        }
    }
}

pub(crate) fn sync_runtime_evidence(script: &mut ScriptState, engine: &Engine) {
    update_runtime_faults(script, &engine.script_slot_faults());
    script.runtime_gaps.clone_from(engine.runtime_gaps());
}

impl ScriptState {
    fn saved(&self) -> Vec<Vec<String>> {
        match &self.latest {
            Some(capture) => crate::persist::saved(&self.loaded, &self.vars, capture),
            None => self.loaded.clone(),
        }
    }

    /// Reapply part-local controls after a replacement engine has run its init scripts.
    fn restore_controls(&self, engine: &mut Engine) {
        if let Some(table) = self.tuning.as_deref() {
            engine.set_microtuning(*table);
        }
        for (&id, &value) in &self.direct_macros {
            engine.set_macro(id, value);
        }
    }

    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn mark_dirty(&mut self) {
        self.look_needed = true;
        self.capture_needed = true;
    }
}

/// Plays events on every part from any thread straight into the audio command ring.
#[derive(Clone)]
pub struct Player(Arc<Channels>);

impl Player {
    pub fn play(&self, event: Event) -> bool {
        self.0.commands.send(Command::Play(event)).is_ok()
    }

    pub fn play_part(&self, part: usize, event: Event) -> bool {
        self.0.commands.send(Command::PlayPart(part, event)).is_ok()
    }

    pub fn panic(&self) -> bool {
        self.0.commands.send(Command::Panic).is_ok()
    }
}

/// The control side: loads parts, sets the mix and asks the audio side.
pub struct Rack {
    channels: Arc<Channels>,
    rate: u32,
    store: Store,
    parts: Vec<Option<Part>>,
    pending: VecDeque<Command>,
    generation: u64,
    saves: Option<PathBuf>,
    picks: VecDeque<picks::Parked>,
    interfaces: Interfaces,
    edit_open: bool,
    native: Vec<native::Native>,
    #[cfg(feature = "compat")]
    snapshot_bases: Vec<Option<Arc<kontra_format_kontakt::SnapshotBase>>>,
    base_plans: Vec<Option<(Option<PathBuf>, Arc<Plan>)>>,
    reload_dormant: Vec<std::collections::HashMap<u32, kontra_engine::Dormant>>,
    lua_runtime: Vec<requests::PartLuaRuntime>,
    known: (u64, Arc<Vec<PathBuf>>),
    multi: Option<PathBuf>,
    banks: Vec<Option<Bank>>,
    multi_outputs: Vec<MultiOutputStrip>,
    multi_midi_ports: Option<[Vec<u32>; 4]>,
    cc_bindings: Vec<CcBinding>,
    cc_learn_target: Option<CcLearnTarget>,
    cc_routes_sent: Vec<Option<CcRoute>>,
    exported_midi: VecDeque<PathBuf>,
    moved: Vec<(PathBuf, PathBuf)>,
    roots: Arc<Vec<PathBuf>>,
    pub(crate) libraries: Vec<(String, PathBuf, bool)>,
    pub(crate) awaiting: Vec<(crate::state::SavedPart, Vec<crate::state::SavedId>)>,
    offers: Vec<crate::relink::Offer>,
    pub(crate) notices: Vec<String>,
    woken: (
        mpsc::Sender<requests::Woken>,
        mpsc::Receiver<requests::Woken>,
    ),
    loads: loader::Loads,
    looks_sent: u64,
    captures_sent: u64,
    edit_reads_sent: u64,
    console: crate::channel_mixer::ConsoleState,
    /// Browser-initiated async loads waiting for `install_built` to succeed before
    /// recording in `prefs.recent`. Control-thread only (never touched on audio thread).
    pending_recent: std::sync::Mutex<Vec<(usize, PathBuf)>>,
    /// Paths of browser-initiated loads that completed `Ok(())` and are ready to be
    /// drained into `Browser::loaded`.
    completed_recent: std::sync::Mutex<Vec<PathBuf>>,
}

/// An instrument read and prepared, ready to install ([`Rack::build_part`]).
pub(crate) struct Built {
    tuning: Result<Option<kontra_engine::MicrotuningTable>, kontra_format::FormatError>,
    loaded: crate::instrument::Loaded,
    saved: Vec<Vec<String>>,
    source: Option<PathBuf>,
    slots: Vec<usize>,
    #[cfg(feature = "compat")]
    waves: crate::ui::Waves,
    #[cfg(feature = "compat")]
    ample_face: Option<kontra_ui_model::Interface>,
    drum_kit_face: Option<kontra_ui_model::Interface>,
    /// A saved project's group levels; empty for a fresh load.
    levels: Vec<kontra_engine::Level>,
    /// Missing-sample relink offers precomputed off the rack lock by the loader thread.
    offers: Option<loader::MissingOffers>,
}

#[cfg(feature = "compat")]
fn is_ample_source(path: &Path) -> bool {
    use kontra_format::{Confidence, Format as _};
    if kontra_format_ample::is_ample_preset_ext(path) {
        return true;
    }
    if path.is_dir() {
        return std::fs::read_dir(path).is_ok_and(|entries| {
            entries.flatten().take(256).any(|entry| {
                let p = entry.path();
                p.is_file() && kontra_format_ample::Ample.sniff(&p, &[]) != Confidence::None
            })
        });
    }
    if kontra_format_ample::Ample.sniff(path, &[]) != Confidence::None {
        return true;
    }
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
    {
        return false;
    }
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let mut head = [0u8; 128];
    let n = std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .unwrap_or(0);
    kontra_format_ample::Ample.sniff(path, head.get(..n).unwrap_or(&[])) != Confidence::None
}

const MAX_PENDING_COMMANDS: usize = 1024;

fn same_slot_edit_target(
    a: &kontra_protocol::mixer::SlotEdit,
    b: &kontra_protocol::mixer::SlotEdit,
) -> bool {
    use kontra_protocol::mixer::SlotEdit as S;
    match (a, b) {
        (S::Bypass(_), S::Bypass(_)) => true,
        (S::Send { send: x, .. }, S::Send { send: y, .. }) => x == y,
        (S::Param { param: x, .. }, S::Param { param: y, .. }) => x == y,
        _ => false,
    }
}

fn same_live_edit_target(
    a: &kontra_engine::edit::LiveEdit,
    b: &kontra_engine::edit::LiveEdit,
) -> bool {
    use kontra_engine::edit::LiveEdit as L;
    match (a, b) {
        (L::InstrumentMix { .. }, L::InstrumentMix { .. }) => true,
        (L::BusMix { bus: x, .. }, L::BusMix { bus: y, .. })
        | (L::BusMute { bus: x, .. }, L::BusMute { bus: y, .. }) => x == y,
        (
            L::BusSend {
                bus: b1, send: s1, ..
            },
            L::BusSend {
                bus: b2, send: s2, ..
            },
        ) => (b1, s1) == (b2, s2),
        (L::GroupMute { group: x, .. }, L::GroupMute { group: y, .. })
        | (L::GroupPurged { group: x, .. }, L::GroupPurged { group: y, .. })
        | (L::GroupMix { group: x, .. }, L::GroupMix { group: y, .. })
        | (L::GroupSource { group: x, .. }, L::GroupSource { group: y, .. })
        | (L::GroupEnvelope { group: x, .. }, L::GroupEnvelope { group: y, .. }) => x == y,
        (
            L::GroupLfo {
                group: g1, lfo: l1, ..
            },
            L::GroupLfo {
                group: g2, lfo: l2, ..
            },
        ) => (g1, l1) == (g2, l2),
        (
            L::EffectBypass {
                at: a1, slot: s1, ..
            },
            L::EffectBypass {
                at: a2, slot: s2, ..
            },
        ) => (a1, s1) == (a2, s2),
        (
            L::EffectParam {
                at: a1,
                slot: s1,
                param: p1,
                ..
            },
            L::EffectParam {
                at: a2,
                slot: s2,
                param: p2,
                ..
            },
        ) => (a1, s1, p1) == (a2, s2, p2),
        (
            L::ModRouteDepth {
                group: g1,
                route: r1,
                ..
            },
            L::ModRouteDepth {
                group: g2,
                route: r2,
                ..
            },
        )
        | (
            L::ModRouteBypass {
                group: g1,
                route: r1,
                ..
            },
            L::ModRouteBypass {
                group: g2,
                route: r2,
                ..
            },
        ) => (g1, r1) == (g2, r2),
        (L::ScriptBypass { slot: x, .. }, L::ScriptBypass { slot: y, .. }) => x == y,
        _ => false,
    }
}

fn widget_kind_is_continuous(kind: &kontra_ui_model::Kind) -> bool {
    use kontra_ui_model::Kind;
    matches!(
        kind,
        Kind::Knob { .. }
            | Kind::Slider { .. }
            | Kind::ValueEdit { .. }
            | Kind::Table { .. }
            | Kind::Xy { .. }
    )
}

fn same_pending_target(a: &Command, b: &Command) -> bool {
    match (a, b) {
        (
            Command::Control {
                part: p1,
                generation: g1,
                slot: s1,
                id: i1,
                cell: c1,
                keys: k1,
                continuous: cont1,
                mouse: m1,
                ..
            },
            Command::Control {
                part: p2,
                generation: g2,
                slot: s2,
                id: i2,
                cell: c2,
                keys: k2,
                continuous: cont2,
                mouse: m2,
                ..
            },
        ) => {
            *cont1
                && *cont2
                && matches!(m1, 0 | 3)
                && matches!(m2, 0 | 3)
                && (p1, g1, s1, i1, c1, k1, m1) == (p2, g2, s2, i2, c2, k2, m2)
        }
        (
            Command::ControlText {
                part: p1,
                generation: g1,
                slot: s1,
                id: i1,
                cell: c1,
                ..
            },
            Command::ControlText {
                part: p2,
                generation: g2,
                slot: s2,
                id: i2,
                cell: c2,
                ..
            },
        ) => (p1, g1, s1, i1, c1) == (p2, g2, s2, i2, c2),
        (
            Command::Widget {
                part: p1,
                generation: g1,
                slot: s1,
                n: n1,
                cell: c1,
                continuous: cont1,
                mouse: m1,
                ..
            },
            Command::Widget {
                part: p2,
                generation: g2,
                slot: s2,
                n: n2,
                cell: c2,
                continuous: cont2,
                mouse: m2,
                ..
            },
        ) => {
            *cont1
                && *cont2
                && matches!(m1, 0 | 3)
                && matches!(m2, 0 | 3)
                && (p1, g1, s1, n1, c1, m1) == (p2, g2, s2, n2, c2, m2)
        }
        (
            Command::SetParam {
                part: p1,
                generation: g1,
                scope: s1,
                addr: a1,
                ..
            },
            Command::SetParam {
                part: p2,
                generation: g2,
                scope: s2,
                addr: a2,
                ..
            },
        ) => (p1, g1, s1, a1) == (p2, g2, s2, a2),
        (
            Command::SetMacro {
                part: p1,
                generation: g1,
                macro_id: m1,
                ..
            },
            Command::SetMacro {
                part: p2,
                generation: g2,
                macro_id: m2,
                ..
            },
        ) => (p1, g1, m1) == (p2, g2, m2),
        (
            Command::SlotEdit {
                part: p1,
                generation: g1,
                at: at1,
                slot: s1,
                edit: e1,
                ..
            },
            Command::SlotEdit {
                part: p2,
                generation: g2,
                at: at2,
                slot: s2,
                edit: e2,
                ..
            },
        ) => (p1, g1, at1, s1) == (p2, g2, at2, s2) && same_slot_edit_target(e1, e2),
        (
            Command::BusMute {
                part: p1,
                generation: g1,
                bus: b1,
                ..
            },
            Command::BusMute {
                part: p2,
                generation: g2,
                bus: b2,
                ..
            },
        )
        | (
            Command::BusMono {
                part: p1,
                generation: g1,
                bus: b1,
                ..
            },
            Command::BusMono {
                part: p2,
                generation: g2,
                bus: b2,
                ..
            },
        ) => (p1, g1, b1) == (p2, g2, b2),
        (
            Command::NoteLength {
                part: p1,
                generation: g1,
                ..
            },
            Command::NoteLength {
                part: p2,
                generation: g2,
                ..
            },
        )
        | (
            Command::Mix {
                part: p1,
                generation: g1,
                ..
            },
            Command::Mix {
                part: p2,
                generation: g2,
                ..
            },
        ) => (p1, g1) == (p2, g2),
        (Command::Macro { n: x, .. }, Command::Macro { n: y, .. }) => x == y,
        (Command::Master(_), Command::Master(_))
        | (Command::Tempo(_), Command::Tempo(_))
        | (Command::ActiveOutputs(_), Command::ActiveOutputs(_)) => true,
        (Command::ConsoleMix { channel: x, .. }, Command::ConsoleMix { channel: y, .. }) => x == y,
        (
            Command::ConsoleFxBypass {
                target: t1,
                slot: s1,
                ..
            },
            Command::ConsoleFxBypass {
                target: t2,
                slot: s2,
                ..
            },
        ) => (t1, s1) == (t2, s2),
        (
            Command::ConsoleFxParam {
                target: t1,
                slot: s1,
                param: p1,
                ..
            },
            Command::ConsoleFxParam {
                target: t2,
                slot: s2,
                param: p2,
                ..
            },
        ) => (t1, s1, p1) == (t2, s2, p2),
        (
            Command::LiveEdit {
                part: p1,
                generation: g1,
                edit: e1,
            },
            Command::LiveEdit {
                part: p2,
                generation: g2,
                edit: e2,
            },
        ) => (p1, g1) == (p2, g2) && same_live_edit_target(e1, e2),
        _ => false,
    }
}

fn command_ui_seq_mut(cmd: &mut Command) -> Option<&mut u64> {
    match cmd {
        Command::Control { ui_seq, .. }
        | Command::ControlText { ui_seq, .. }
        | Command::Widget { ui_seq, .. }
        | Command::SetParam { ui_seq, .. }
        | Command::SetMacro { ui_seq, .. }
        | Command::SlotEdit { ui_seq, .. }
        | Command::BusMute { ui_seq, .. }
        | Command::BusMono { ui_seq, .. } => Some(ui_seq),
        _ => None,
    }
}

fn command_ui_seq(cmd: &Command) -> u64 {
    match *cmd {
        Command::Control { ui_seq, .. }
        | Command::ControlText { ui_seq, .. }
        | Command::Widget { ui_seq, .. }
        | Command::SetParam { ui_seq, .. }
        | Command::SetMacro { ui_seq, .. }
        | Command::SlotEdit { ui_seq, .. }
        | Command::BusMute { ui_seq, .. }
        | Command::BusMono { ui_seq, .. } => ui_seq,
        _ => 0,
    }
}

fn is_note_off_event(event: &Event) -> bool {
    match *event {
        Event::NoteOff(_) | Event::NoteOffVelocity(_, _) | Event::Choke(_) => true,
        Event::Ump([word, _]) => {
            let mt = (word >> 28) as u8;
            let status = ((word >> 16) as u8) & 0xF0;
            match mt {
                0x2 => status == 0x80 || (status == 0x90 && (word & 0x7F) == 0),
                0x4 => status == 0x80,
                _ => false,
            }
        }
        _ => false,
    }
}

fn is_evictable_pending(cmd: &Command) -> bool {
    match cmd {
        Command::Play(ev) | Command::PlayPart(_, ev) => !is_note_off_event(ev),
        Command::Control { .. }
        | Command::ControlText { .. }
        | Command::Widget { .. }
        | Command::SetParam { .. }
        | Command::SetMacro { .. }
        | Command::SlotEdit { .. }
        | Command::BusMute { .. }
        | Command::BusMono { .. }
        | Command::NoteLength { .. }
        | Command::Mix { .. }
        | Command::LiveEdit { .. }
        | Command::ConsoleMix { .. }
        | Command::ConsoleFxBypass { .. }
        | Command::ConsoleFxParam { .. }
        | Command::Master(_)
        | Command::Tempo(_)
        | Command::ActiveOutputs(_) => true,
        _ => false,
    }
}

fn script_cmd_part(cmd: &Command) -> Option<usize> {
    match *cmd {
        Command::Control { part, .. }
        | Command::ControlText { part, .. }
        | Command::ControlDrop { part, .. }
        | Command::DropItem { part, .. }
        | Command::Widget { part, .. } => Some(part),
        _ => None,
    }
}

fn is_discrete_script_barrier(cmd: &Command, part: usize) -> bool {
    match *cmd {
        Command::Control {
            part: p,
            continuous,
            mouse,
            ..
        }
        | Command::Widget {
            part: p,
            continuous,
            mouse,
            ..
        } => p == part && (!continuous || !matches!(mouse, 0 | 3)),
        Command::ControlText { part: p, .. }
        | Command::ControlDrop { part: p, .. }
        | Command::DropItem { part: p, .. } => p == part,
        _ => false,
    }
}

fn pending_coalesce_barrier(queued: &Command, incoming: &Command) -> bool {
    if matches!(
        queued,
        Command::Install { .. }
            | Command::Zones { .. }
            | Command::Unpurged { .. }
            | Command::Effect { .. }
            | Command::Remove { .. }
            | Command::Multi(_)
            | Command::Panic
            | Command::Capture(_)
            | Command::Recall(_)
            | Command::File { .. }
            | Command::Sound { .. }
            | Command::SwapGroup(_)
            | Command::SwapScript(_)
            | Command::ConsoleFxSwap { .. }
            | Command::OutputGains(_)
            | Command::MidiPorts(_)
            | Command::ClearCcRoutes
    ) {
        return true;
    }
    if let Some(in_part) = script_cmd_part(incoming)
        && is_discrete_script_barrier(queued, in_part)
    {
        return true;
    }
    false
}

fn is_coalesceable_pending(cmd: &Command) -> bool {
    match *cmd {
        Command::Control {
            continuous, mouse, ..
        }
        | Command::Widget {
            continuous, mouse, ..
        } => continuous && matches!(mouse, 0 | 3),
        Command::ControlText { .. }
        | Command::SetParam { .. }
        | Command::SetMacro { .. }
        | Command::SlotEdit { .. }
        | Command::BusMute { .. }
        | Command::BusMono { .. }
        | Command::NoteLength { .. }
        | Command::Mix { .. }
        | Command::Macro { .. }
        | Command::Master(_)
        | Command::Tempo(_)
        | Command::ActiveOutputs(_)
        | Command::ConsoleMix { .. }
        | Command::ConsoleFxBypass { .. }
        | Command::ConsoleFxParam { .. }
        | Command::LiveEdit { .. } => true,
        _ => false,
    }
}

fn push_pending_coalesced(queue: &mut VecDeque<Command>, mut cmd: Command) {
    if is_coalesceable_pending(&cmd) {
        for queued in queue.iter_mut().rev() {
            if same_pending_target(queued, &cmd) {
                let prev_seq = command_ui_seq(queued);
                if prev_seq > 0
                    && let Some(seq) = command_ui_seq_mut(&mut cmd)
                {
                    *seq = (*seq).max(prev_seq);
                }
                *queued = cmd;
                return;
            }
            if pending_coalesce_barrier(queued, &cmd) {
                break;
            }
        }
    }
    while queue.len() >= MAX_PENDING_COMMANDS {
        let Some(idx) = queue.iter().position(is_evictable_pending) else {
            break;
        };
        let _ = queue.remove(idx);
    }
    queue.push_back(cmd);
}

fn check_part(part: usize) -> Result<(), crate::Error> {
    if part >= MAX_PARTS {
        Err(crate::Error::PartOutOfRange {
            part,
            max: MAX_PARTS,
        })
    } else {
        Ok(())
    }
}

fn epoch_advanced(cells: &[AtomicU64; MAX_PARTS], part: usize, seen: u64) -> bool {
    let audio = cells.get(part).map_or(0, |e| e.load(Ordering::Acquire));
    audio != 0 && audio != seen
}

impl Rack {
    /// A rack rendering at `rate`, and the audio side that plays it.
    #[must_use]
    pub fn new(rate: u32, store: Store, max_block: usize) -> (Self, RackAudio) {
        let channels = Arc::new(Channels {
            commands: Ring::new(256),
            retired: Ring::new(64),
            captured: Ring::new(2 * MAX_PARTS),
            recalled: Ring::new(2 * MAX_PARTS),
            requests: Ring::new(16 * MAX_PARTS),
            units: Ring::new(16 * MAX_PARTS),
            sounds: Ring::new(256),
            zones: requests::ZoneRings::new(MAX_PARTS),
            unpurges: Ring::new(256 * MAX_PARTS),
            files: Ring::new(16 * MAX_PARTS),
            filed: Ring::new(16 * MAX_PARTS),
            looks: Ring::new(2 * MAX_PARTS),
            edit_frames: Ring::new(2 * MAX_PARTS),
            retired_groups: Ring::new(4 * MAX_PARTS),
            retired_scripts: Ring::new(4 * MAX_PARTS),
            retired_racks: Ring::new(64),
            program_changes: Ring::new(2 * MAX_PARTS),
            has_bank: std::array::from_fn(|_| AtomicBool::new(false)),
            lua_midi_flags: std::array::from_fn(|_| Arc::new(AtomicU8::new(0))),
            cc_learn_armed: AtomicBool::new(false),
            cc_learned: Ring::new(16),
            typed: Ring::new(16),
            meters: MeterCells::default(),
            stats: StatCells::default(),
            ui_epochs: std::array::from_fn(|_| AtomicU64::new(0)),
            persist_epochs: std::array::from_fn(|_| AtomicU64::new(0)),
            telemetry_epochs: std::array::from_fn(|_| AtomicU64::new(0)),
            wake_tick: AtomicBool::new(false),
            perf_profiling: AtomicBool::new(
                std::env::var_os("KONTRA_PERF_AUDIT").is_some_and(|v| v == "1"),
            ),
            interfaces_shown: AtomicBool::new(true),
            edit_open: AtomicBool::new(false),
            part_audible: std::array::from_fn(|_| AtomicBool::new(false)),
        });
        let audio = RackAudio::new(Arc::clone(&channels), store.client(), rate, max_block);
        let rack = Self {
            channels,
            rate,
            store,
            parts: (0..MAX_PARTS).map(|_| None).collect(),
            saves: None,
            picks: VecDeque::new(),
            pending: VecDeque::new(),
            interfaces: Interfaces::Shown,
            edit_open: false,
            generation: 0,
            native: Vec::new(),
            #[cfg(feature = "compat")]
            snapshot_bases: (0..MAX_PARTS).map(|_| None).collect(),
            base_plans: (0..MAX_PARTS).map(|_| None).collect(),
            reload_dormant: (0..MAX_PARTS)
                .map(|_| std::collections::HashMap::new())
                .collect(),
            lua_runtime: (0..MAX_PARTS)
                .map(|_| requests::PartLuaRuntime::default())
                .collect(),
            known: (0, Arc::default()),
            loads: loader::Loads::default(),
            looks_sent: 0,
            captures_sent: 0,
            edit_reads_sent: 0,
            multi: None,
            banks: (0..MAX_PARTS).map(|_| None).collect(),
            multi_outputs: Vec::new(),
            multi_midi_ports: None,
            cc_bindings: Vec::new(),
            cc_learn_target: None,
            cc_routes_sent: vec![None; MAX_CC_ROUTES],
            exported_midi: VecDeque::new(),
            moved: Vec::new(),
            roots: Arc::default(),
            libraries: Vec::new(),
            awaiting: Vec::new(),
            offers: Vec::new(),
            notices: Vec::new(),
            woken: mpsc::channel(),
            console: crate::channel_mixer::ConsoleState::new(),
            pending_recent: std::sync::Mutex::new(Vec::new()),
            completed_recent: std::sync::Mutex::new(Vec::new()),
        };
        (rack, audio)
    }

    #[inline]
    fn part(&self, part: usize) -> Option<&Part> {
        self.parts.get(part).and_then(Option::as_ref)
    }

    #[inline]
    fn part_mut(&mut self, part: usize) -> Option<&mut Part> {
        self.parts.get_mut(part).and_then(Option::as_mut)
    }

    /// All performing (`make_perfview`) script slot indices available on `part`.
    #[must_use]
    pub fn perf_slots(&self, part: usize) -> &[usize] {
        self.part(part)
            .and_then(|p| p.view.as_ref())
            .map_or(&[], crate::view::View::perf_slots)
    }

    /// The currently active performance-view script slot index for `part`.
    #[must_use]
    pub fn active_perf_slot(&self, part: usize) -> usize {
        self.part(part)
            .and_then(|p| p.view.as_ref())
            .map_or(0, crate::view::View::active_perf_slot)
    }

    /// Switches `part`'s displayed face to performance-view script `slot`.
    /// Returns `true` when `slot` is a valid performing slot on `part`.
    pub fn set_perf_slot(&mut self, part: usize, slot: usize) -> bool {
        let Some(p) = self.part_mut(part) else {
            return false;
        };
        let Some(view) = p.view.as_mut() else {
            return false;
        };
        if view.set_perf_slot(slot) {
            p.script.look_needed = true;
            true
        } else {
            false
        }
    }

    /// Per-script-slot load & compile status for `part` (both compiled and failed slots).
    #[must_use]
    pub fn part_script_statuses(&self, part: usize) -> &[ScriptSlotStatus] {
        self.part(part)
            .map_or(&[], |p| p.script.statuses.as_slice())
    }

    /// Live runtime script VM faults for `part` as `(slot, name, faults)` per compiled script.
    #[must_use]
    pub fn part_runtime_faults(&self, part: usize) -> Vec<(usize, String, kontra_engine::Faults)> {
        self.part(part)
            .map_or_else(Vec::new, |p| p.script.runtime_faults.clone())
    }

    /// Actionable observed runtime script gaps for `part` (unhandled script actions,
    /// unanswered and held-only engine parameter addresses/counts, and bounded
    /// overflow summaries) captured at init and refreshed during playback.
    #[must_use]
    pub fn part_runtime_gaps(&self, part: usize) -> Vec<String> {
        self.part(part)
            .map_or_else(Vec::new, |p| format_runtime_gaps(&p.script))
    }

    /// Requests a one-shot live telemetry / `script_faults()` refresh for `part`
    /// on the next [`Rack::tick`] (zero idle polling overhead).
    pub fn request_telemetry_refresh(&mut self, part: usize) {
        if let Some(p) = self.part_mut(part) {
            p.script.look_needed = true;
            p.script.telemetry_needed = true;
        }
    }

    /// Deduplicated missing `.nka`/`.mid` script file paths recorded for `part`.
    #[must_use]
    pub fn part_missing_files(&self, part: usize) -> Vec<String> {
        let Some(p) = self.part(part) else {
            return Vec::new();
        };
        p.script
            .missing_files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Honest load summary counters for `part` (format, groups, translated vs prepared zones,
    /// unprepared reasons, missing samples, and performing script slots).
    #[must_use]
    pub fn part_load_summary(&self, part: usize) -> Option<PartLoadSummary> {
        let p = self.part(part)?;
        let mut summary = p.script.load_summary.clone().or_else(|| {
            let plan = p.plan.as_deref()?;
            Some(PartLoadSummary {
                format: edit_bridge::detect_format_tag(
                    p.path.as_deref().or(p.source.as_deref()),
                    plan,
                ),
                groups: plan.groups.len(),
                zones_translated: plan.zones.len(),
                zones_prepared: plan.zones.len(),
                zones_dormant: 0,
                unprepared_reasons: Vec::new(),
                missing_samples: 0,
                perfview_slots: Vec::new(),
            })
        })?;
        summary.perfview_slots = p
            .view
            .as_ref()
            .map(|v| v.perf_slots().to_vec())
            .unwrap_or_default();
        Some(summary)
    }

    #[must_use]
    pub fn player(&self) -> Player {
        Player(Arc::clone(&self.channels))
    }

    #[must_use]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Enables or disables opt-in audio-thread stage timing and click scanning.
    /// Off by default in production so the audio thread performs zero clock syscalls.
    pub fn set_perf_profiling(&self, enabled: bool) {
        self.channels
            .perf_profiling
            .store(enabled, Ordering::Relaxed);
    }

    /// Whether opt-in audio-thread performance profiling is currently enabled.
    #[must_use]
    pub fn perf_profiling(&self) -> bool {
        self.channels.perf_profiling.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut Store {
        &mut self.store
    }

    #[must_use]
    pub fn parts(&self) -> &[Option<Part>] {
        &self.parts
    }

    /// Number of commands currently buffered in `pending` waiting for the audio ring.
    #[must_use]
    pub fn pending_commands(&self) -> usize {
        self.pending.len()
    }

    pub(crate) fn send_coalesced(&mut self, command: Command) {
        if self.pending.is_empty() {
            if let Err(c) = self.channels.commands.send(command) {
                self.pending.push_back(c);
            }
        } else {
            push_pending_coalesced(&mut self.pending, command);
        }
    }

    pub(crate) fn coalesce_pending(&mut self) {
        if self.pending.len() <= 1 {
            return;
        }
        let old = std::mem::take(&mut self.pending);
        let mut compacted = VecDeque::with_capacity(old.len().min(MAX_PENDING_COMMANDS));
        for cmd in old {
            push_pending_coalesced(&mut compacted, cmd);
        }
        self.pending = compacted;
    }

    #[must_use]
    pub fn part_generation(&self, part: usize) -> Option<u64> {
        self.part(part).map(|p| p.script.generation)
    }

    #[must_use]
    pub fn looks_sent(&self) -> u64 {
        self.looks_sent
    }

    #[must_use]
    pub fn captures_sent(&self) -> u64 {
        self.captures_sent
    }

    #[must_use]
    pub fn edit_reads_sent(&self) -> u64 {
        self.edit_reads_sent
    }

    /// Gates `Command::ReadEdit` readbacks to when the Edit tab / editor actually needs them.
    pub fn set_edit_open(&mut self, open: bool) {
        if !self.edit_open && open {
            for p in self.parts.iter_mut().flatten() {
                p.editor_state.edit_dirty = true;
            }
        }
        self.edit_open = open;
        self.channels.edit_open.store(open, Ordering::Release);
    }

    #[must_use]
    pub fn edit_open(&self) -> bool {
        self.edit_open
    }

    #[must_use]
    pub fn channels(&self) -> &Channels {
        &self.channels
    }

    /// The first part with nothing loaded and nothing loading.
    #[must_use]
    pub fn free(&self) -> Option<usize> {
        let loading = |n: usize| self.running().any(|p| p.part == n);
        self.parts
            .iter()
            .enumerate()
            .find_map(|(n, p)| (p.is_none() && !loading(n)).then_some(n))
    }

    /// Reads, prepares and starts the instrument at `path`, then hands it to `part`.
    ///
    /// # Errors
    /// When the file is not readable or `part` is past the rack.
    pub fn load(&mut self, part: usize, path: &Path) -> Result<(), crate::Error> {
        check_part(part)?;
        if let Some(progress) = self.store.progress() {
            progress.begin();
        }
        if self.background_loads() {
            #[cfg(feature = "compat")]
            let bases = {
                let own = self.snapshot_bases.get(part).cloned().flatten();
                own.into_iter()
                    .chain(self.snapshot_bases.iter().flatten().cloned())
                    .collect()
            };
            let preset_hint = self.preset_hint(part).map(Box::new);
            let mut job = loader::Job::new(part, path.to_owned());
            job.kind = loader::JobKind::Load {
                restore: None,
                #[cfg(feature = "compat")]
                bases,
                preset_hint,
            };
            return self.post(job);
        }
        let path = &crate::relink::resolve(&self.libraries, path, &[]);
        if let Some(done) = self.load_preset(part, path) {
            return done;
        }
        #[cfg(feature = "compat")]
        if kontra_format_kontakt::is_multi(path) {
            return self.load_multi(part, path);
        }
        let mut job = loader::Job::new(part, path.to_owned());
        #[cfg(feature = "compat")]
        let bases = {
            let own = self.snapshot_bases.get(part).cloned().flatten();
            own.into_iter()
                .chain(self.snapshot_bases.iter().flatten().cloned())
                .collect()
        };
        job.kind = loader::JobKind::Load {
            restore: None,
            #[cfg(feature = "compat")]
            bases,
            preset_hint: None,
        };
        self.post(job)
    }

    /// Returns a cached open Kontakt [`SnapshotBase`] matching `base`.
    #[cfg(feature = "compat")]
    pub(super) fn snapshot_base_for(
        &self,
        part: usize,
        base: &Path,
    ) -> Option<Arc<kontra_format_kontakt::SnapshotBase>> {
        self.snapshot_bases
            .get(part)
            .and_then(Option::as_ref)
            .into_iter()
            .chain(self.snapshot_bases.iter().flatten())
            .find(|b| b.path() == base)
            .map(Arc::clone)
    }

    #[cfg(feature = "compat")]
    fn load_multi(&mut self, part: usize, path: &Path) -> Result<(), crate::Error> {
        let mut loaded =
            kontra_format_kontakt::multi_load(path, None, &kontra_library::kontakt::candidates())?;
        loaded
            .failed
            .extend(Rack::multi_script_notices(loaded.script_diagnostics));
        if loaded.slots.is_empty() {
            return Err(crate::Error::Multi(loaded.failed.join("; ")));
        }
        if loaded.slots.iter().any(|s| s.sounds) {
            for s in loaded.slots.iter().filter(|s| !s.sounds) {
                loaded.failed.push(format!(
                    "slot {} ({}): sounds nothing itself and no part is on its channel, so its notes reach nothing",
                    s.index + 1,
                    s.instrument.name
                ));
            }
            loaded.slots.retain(|s| s.sounds);
        }
        if let ([slot], Some(name)) = (loaded.slots.as_mut_slice(), path.file_stem()) {
            slot.instrument.name = name.to_string_lossy().into_owned();
        }
        self.install_multi_scripts(Some(path), loaded.scripts);
        self.apply_multi_metadata(&loaded.outputs, loaded.midi_ports);
        let main_strips: Vec<&kontra_format_kontakt::OutputStrip> =
            loaded.outputs.iter().filter(|o| o.routing < 0).collect();
        let aux_strips: Vec<&kontra_format_kontakt::OutputStrip> =
            loaded.outputs.iter().filter(|o| o.routing >= 0).collect();
        self.notices.extend(
            loaded
                .failed
                .iter()
                .map(|f| format!("{}: {f}", path.display())),
        );
        for (at, slot) in (part..MAX_PARTS).zip(loaded.slots) {
            let own = path.join(slot.index.to_string());
            let apply_strip_fx = |inst: &mut ir::Instrument, out_slot: u16| {
                if let Some(strip) = main_strips
                    .iter()
                    .find(|s| s.index == usize::from(out_slot))
                    .or_else(|| main_strips.get(usize::from(out_slot)))
                {
                    for fx in strip.fx.iter().flatten() {
                        inst.main.push(Some(fx.clone()));
                    }
                }
                for aux in &aux_strips {
                    let Ok(aux_idx) = usize::try_from(aux.routing) else {
                        continue;
                    };
                    if aux_idx >= 8 {
                        continue;
                    }
                    if let Some(first_fx) = aux.fx.iter().flatten().next() {
                        if inst.sends.len() <= aux_idx {
                            inst.sends.resize(aux_idx + 1, None);
                        }
                        if let Some(slot_ref) = inst.sends.get_mut(aux_idx)
                            && slot_ref.is_none()
                        {
                            *slot_ref = Some(first_fx.clone());
                        }
                    }
                }
            };
            let mut instrument = slot.instrument;
            instrument.source_path = Some(own.clone());
            apply_strip_fx(&mut instrument, slot.output);
            let initial_prog = u8::try_from(slot.program).unwrap_or(0).min(127);
            let bank = if !slot.bank.is_empty() {
                let mut programs = BTreeMap::new();
                programs.insert(
                    initial_prog,
                    BankEntry {
                        program: initial_prog,
                        name: instrument.name.clone(),
                        instrument: Arc::new(instrument.clone()),
                        source_path: Some(own.clone()),
                    },
                );
                for (prog_id, mut bank_inst) in slot.bank {
                    if let Ok(prog) = u8::try_from(prog_id)
                        && prog <= 127
                    {
                        let prog_path = own.join(format!("p{prog}"));
                        bank_inst.source_path = Some(prog_path.clone());
                        apply_strip_fx(&mut bank_inst, slot.output);
                        programs.insert(
                            prog,
                            BankEntry {
                                program: prog,
                                name: bank_inst.name.clone(),
                                instrument: Arc::new(bank_inst),
                                source_path: Some(prog_path),
                            },
                        );
                    }
                }
                Some(Bank {
                    active: initial_prog,
                    programs,
                })
            } else {
                None
            };
            self.load_ir(at, instrument, Some(own))?;
            if let Some(slot_bank) = self.banks.get_mut(at) {
                *slot_bank = bank;
            }
            if let Some(flag) = self.channels.has_bank.get(at) {
                flag.store(
                    self.banks.get(at).is_some_and(Option::is_some),
                    Ordering::Release,
                );
            }
            let channel = u8::try_from(slot.channel)
                .ok()
                .filter(|&c| c <= 64)
                .unwrap_or(0);
            let resolved_out = main_strips
                .iter()
                .position(|s| s.index == usize::from(slot.output))
                .unwrap_or(usize::from(slot.output));
            let output = u8::try_from(resolved_out.min(OUTPUTS - 1)).unwrap_or(0);
            if let Some(mix) = self.part(at).map(|p| p.mix) {
                self.set_mix(
                    at,
                    Mix {
                        channel,
                        output,
                        ..mix
                    },
                );
            }
        }
        Ok(())
    }

    #[cfg(feature = "compat")]
    fn apply_multi_metadata(
        &mut self,
        outputs: &[kontra_format_kontakt::OutputStrip],
        midi_ports: Option<[Vec<u32>; 4]>,
    ) {
        self.multi_outputs = outputs
            .iter()
            .map(|o| MultiOutputStrip {
                index: o.index,
                name: o.name.clone(),
                channels: o.channels,
                routing: o.routing,
                level: o.level,
                fx: o.fx.clone(),
            })
            .collect();
        let mut gains = [1.0f32; OUTPUTS];
        for (i, strip) in outputs
            .iter()
            .filter(|o| o.routing < 0)
            .take(OUTPUTS)
            .enumerate()
        {
            if let Some(g) = gains.get_mut(i)
                && strip.level.is_finite()
                && strip.level >= 0.0
            {
                *g = strip.level;
            }
        }
        self.send(Command::OutputGains(gains));
        let port_table = midi_ports.as_ref().map(encode_midi_port_table);
        self.multi_midi_ports = midi_ports;
        self.send(Command::MidiPorts(port_table));
    }

    /// Output and Aux strips from the most recently loaded `.nkm` multi.
    #[must_use]
    pub fn multi_outputs(&self) -> &[MultiOutputStrip] {
        &self.multi_outputs
    }

    /// Port A–D MIDI channel maps from the most recently loaded `.nkm` multi.
    #[must_use]
    pub fn multi_midi_ports(&self) -> Option<&[Vec<u32>; 4]> {
        self.multi_midi_ports.as_ref()
    }

    /// Applies multi output strips and MIDI port mappings directly (used by `.nkm` loads and tests).
    #[cfg(feature = "compat")]
    pub fn set_multi_routing(
        &mut self,
        outputs: &[kontra_format_kontakt::OutputStrip],
        midi_ports: Option<[Vec<u32>; 4]>,
    ) {
        self.apply_multi_metadata(outputs, midi_ports);
    }

    /// The `.nkb` instrument bank attached to `part`, if any.
    #[must_use]
    pub fn bank(&self, part: usize) -> Option<&Bank> {
        self.banks.get(part).and_then(Option::as_ref)
    }

    /// Loads an `.nkb`-style bank of `(program, instrument)` entries into `part`
    /// and activates `initial` (or the first available program).
    ///
    /// # Errors
    /// When `part` is out of range or `entries` is empty.
    pub fn load_bank(
        &mut self,
        part: usize,
        entries: Vec<(u8, ir::Instrument)>,
        initial: u8,
        path: Option<PathBuf>,
    ) -> Result<(), crate::Error> {
        check_part(part)?;
        let mut programs = BTreeMap::new();
        for (prog, inst) in entries {
            if prog <= 127 {
                programs.insert(
                    prog,
                    BankEntry {
                        program: prog,
                        name: inst.name.clone(),
                        instrument: Arc::new(inst),
                        source_path: path.as_ref().map(|p| p.join(format!("p{prog}"))),
                    },
                );
            }
        }
        let active = if programs.contains_key(&initial) {
            initial
        } else if let Some(&first) = programs.keys().next() {
            first
        } else {
            return Err(crate::Error::Multi(
                "instrument bank has no programs".into(),
            ));
        };
        let Some(entry) = programs.get(&active).cloned() else {
            return Ok(());
        };
        self.load_ir(part, (*entry.instrument).clone(), entry.source_path)?;
        if let Some(slot_bank) = self.banks.get_mut(part) {
            *slot_bank = Some(Bank { active, programs });
        }
        if let Some(flag) = self.channels.has_bank.get(part) {
            flag.store(true, Ordering::Release);
        }
        Ok(())
    }

    /// Switches `part` to bank program `program` (0..=127), rebuilding the
    /// engine on the control thread and click-free crossfading on audio.
    /// Returns `Ok(true)` when switched, `Ok(false)` when `part` has no bank,
    /// lacks `program`, or is already on `program`.
    ///
    /// # Errors
    /// When `part` is out of range.
    pub fn select_bank_program(&mut self, part: usize, program: u8) -> Result<bool, crate::Error> {
        check_part(part)?;
        let program = program & 0x7F;
        let entry = {
            let Some(bank) = self.banks.get(part).and_then(Option::as_ref) else {
                return Ok(false);
            };
            if bank.active == program {
                return Ok(false);
            }
            let Some(entry) = bank.programs.get(&program) else {
                return Ok(false);
            };
            entry.clone()
        };
        let built = Self::build_part(
            (*entry.instrument).clone(),
            self.rate,
            &mut self.store,
            &self.moved,
            self.saves.as_deref(),
            &BTreeMap::new(),
        );
        self.install_built(
            part,
            built,
            entry.source_path,
            &crate::state::LiveSlots::default(),
            BTreeMap::new(),
        )?;
        if let Some(Some(bank)) = self.banks.get_mut(part) {
            bank.active = program;
        }
        Ok(true)
    }

    /// Arms MIDI CC Learn for `widget` (and optional `cell` axis on `ui_xy`) of `part`.
    /// Returns `false` if the widget is missing, forbids automation, or is a non-automatable kind (e.g. `ui_button`).
    pub fn arm_cc_learn(&mut self, part: usize, widget: usize, cell: Option<usize>) -> bool {
        let Some(p) = self.part(part) else {
            return false;
        };
        let Some(view) = p.view.as_ref() else {
            return false;
        };
        let Some(w) = view.tree().widgets.get(widget) else {
            return false;
        };
        let Some((min, max, steps)) = cc_widget_span(w, cell) else {
            return false;
        };
        while self.channels.cc_learned.recv().is_some() {}
        self.cc_learn_target = Some(CcLearnTarget {
            part,
            widget: w.name.clone(),
            cell,
            min,
            max,
            steps,
        });
        self.channels.cc_learn_armed.store(true, Ordering::Release);
        true
    }

    /// Cancels any active MIDI CC Learn armed state.
    pub fn cancel_cc_learn(&mut self) {
        self.cc_learn_target = None;
        self.channels.cc_learn_armed.store(false, Ordering::Release);
        while self.channels.cc_learned.recv().is_some() {}
    }

    /// Currently armed MIDI CC Learn target `(part, widget_name, cell)`, if any.
    #[must_use]
    pub fn cc_learn_armed(&self) -> Option<(usize, &str, Option<usize>)> {
        self.cc_learn_target
            .as_ref()
            .map(|t| (t.part, t.widget.as_str(), t.cell))
    }

    /// Binds MIDI CC `binding.cc` (`0..=127`) to a part widget, replacing any
    /// previous binding for the same `(part, widget, cell)`.
    pub fn bind_cc(&mut self, mut binding: CcBinding) {
        binding.cc &= 0x7F;
        self.cc_bindings.retain(|b| {
            !(b.part == binding.part && b.widget == binding.widget && b.cell == binding.cell)
        });
        self.cc_bindings.push(binding);
        self.sync_cc_routes();
    }

    /// Removes any MIDI CC Learn binding targeting `(part, widget, cell)`.
    pub fn unlearn_cc(&mut self, part: usize, widget: &str, cell: Option<usize>) -> bool {
        let before = self.cc_bindings.len();
        self.cc_bindings
            .retain(|b| !(b.part == part && b.widget == widget && b.cell == cell));
        let removed = self.cc_bindings.len() != before;
        if removed {
            self.sync_cc_routes();
        }
        removed
    }

    /// Removes MIDI CC Learn bindings for one `part`, or all parts when `None`.
    pub fn clear_cc_bindings(&mut self, part: Option<usize>) {
        match part {
            Some(p) => self.cc_bindings.retain(|b| b.part != p),
            None => self.cc_bindings.clear(),
        }
        self.sync_cc_routes();
    }

    /// Active MIDI CC Learn bindings.
    #[must_use]
    pub fn cc_bindings(&self) -> &[CcBinding] {
        &self.cc_bindings
    }

    /// Bound MIDI CC number for `(part, widget, cell)`, if any.
    #[must_use]
    pub fn cc_binding_for(&self, part: usize, widget: &str, cell: Option<usize>) -> Option<u8> {
        self.cc_bindings
            .iter()
            .find(|b| b.part == part && b.widget == widget && b.cell == cell)
            .map(|b| b.cc)
    }

    pub(crate) fn restore_cc_bindings(&mut self, bindings: Vec<CcBinding>) {
        self.cancel_cc_learn();
        self.cc_bindings = bindings;
        self.sync_cc_routes();
    }

    fn complete_cc_learn(&mut self, cc: u8) {
        let Some(target) = self.cc_learn_target.take() else {
            return;
        };
        self.channels.cc_learn_armed.store(false, Ordering::Release);
        self.bind_cc(CcBinding {
            cc: cc & 0x7F,
            channel: None,
            part: target.part,
            widget: target.widget,
            cell: target.cell,
            min: target.min,
            max: target.max,
            steps: target.steps,
        });
    }

    fn sync_cc_routes(&mut self) {
        let mut desired: Vec<Option<CcRoute>> = vec![None; MAX_CC_ROUTES];
        let mut next = 0usize;
        for b in &self.cc_bindings {
            let Some(slot) = desired.get_mut(next) else {
                break;
            };
            if let Some(target) = self.cc_target_for(b) {
                *slot = Some(CcRoute {
                    cc: b.cc,
                    channel: b.channel,
                    target,
                });
                next += 1;
            }
        }
        if desired.iter().all(Option::is_none) && self.cc_routes_sent.iter().any(Option::is_some) {
            self.cc_routes_sent.fill(None);
            self.send(Command::ClearCcRoutes);
            return;
        }
        let mut diffs = Vec::new();
        for (idx, (&want, sent)) in desired
            .iter()
            .zip(self.cc_routes_sent.iter_mut())
            .enumerate()
        {
            if want != *sent {
                *sent = want;
                diffs.push((idx, want));
            }
        }
        for (idx, route) in diffs {
            self.send(Command::CcRoute { idx, route });
        }
    }

    fn cc_target_for(&self, b: &CcBinding) -> Option<MacroTarget> {
        let part = self.part(b.part)?;
        let generation = part.script.generation();
        let view = part.view.as_ref()?;
        let widget = view
            .tree()
            .widgets
            .iter()
            .position(|w| w.name == b.widget)?;
        let w = view.tree().widgets.get(widget)?;
        cc_widget_span(w, b.cell)?;
        let (slot, control) = match view.widget(widget) {
            Some((slot, n)) => match b.cell.and_then(|c| u8::try_from(c).ok()) {
                Some(cell) => (slot, Control::WidgetCell(n, cell)),
                None => (slot, Control::Widget(n)),
            },
            None => {
                let (slot, id, _) = view.control(widget, b.min)?;
                match (&w.kind, &w.value) {
                    (kontra_ui_model::Kind::Xy { .. }, _) => {
                        let cell = u8::try_from(b.cell.unwrap_or(0)).ok()?;
                        (slot, Control::RealCell(id, cell))
                    }
                    (_, Some(kontra_ui_model::Value::Real(_))) => (slot, Control::Real(id)),
                    _ => (slot, Control::Integer(id)),
                }
            }
        };
        let scale = if b.steps.is_empty() || b.steps.len() > STEPS {
            Scale::Range {
                min: b.min,
                max: b.max,
            }
        } else {
            let len = u8::try_from(b.steps.len()).ok()?;
            let mut values = [0; STEPS];
            for (v, &s) in values.iter_mut().zip(&b.steps) {
                *v = s;
            }
            Scale::Steps { values, len }
        };
        Some(MacroTarget {
            part: b.part,
            generation,
            slot,
            control,
            scale,
        })
    }

    /// Requests an RT-safe MIDI drag-out export of `part`'s MIDI object export
    /// area `area_idx` (`$CONTROL_PAR_MIDI_EXPORT_AREA_IDX`, `0..=512`).
    /// Once the audio thread populates the pre-allocated SMF buffer and
    /// [`Rack::tick`] writes the temp `.mid` file, retrieve its path with
    /// [`Self::take_exported_midi`].
    pub fn request_midi_export(&mut self, part: usize, area_idx: i32) -> bool {
        self.request_midi_export_named(part, area_idx, None)
    }

    /// Like [`Self::request_midi_export`], with a fallback file name (for
    /// example the dragged label's caption) when the MIDI object itself has
    /// no export-area or loaded-file name.
    pub fn request_midi_export_named(
        &mut self,
        part: usize,
        area_idx: i32,
        name: Option<&str>,
    ) -> bool {
        let Some(p) = self.part(part) else {
            return false;
        };
        let generation = p.script.generation;
        let area = area_idx.clamp(0, 512);
        let request = kontra_engine::files::FileRequest {
            slot: 0,
            id: 0,
            base: 0,
            len: 4096,
            kind: kontra_engine::files::ArrayKind::Int,
            path: kontra_engine::Text::from_str_cut(files::MIDI_DND_EXPORT_TAG).0,
            name: kontra_engine::Text::from_str_cut(name.unwrap_or("").trim()).0,
            save: true,
            midi: Some([0, -1, area]),
            detect: None,
            navigate: None,
        };
        let reply = Box::new(kontra_engine::files::FileReply {
            request,
            loaded: None,
            ints: Vec::new(),
            texts: Vec::new(),
            written: None,
            midi: Some(kontra_engine::midi_file::Smf {
                events: Vec::with_capacity(4096),
                division: 0,
                tracks: 0,
                area: kontra_engine::midi_file::Area::WHOLE,
            }),
            detected: None,
        });
        self.send(Command::File {
            part,
            generation,
            reply,
        });
        true
    }

    /// Takes the next temporary `.mid` file produced by [`Self::request_midi_export`]
    /// for OS outbound drag-and-drop.
    pub fn take_exported_midi(&mut self) -> Option<PathBuf> {
        self.exported_midi.pop_front()
    }

    #[must_use]
    pub fn multi(&self) -> Option<&Path> {
        self.multi.as_deref()
    }

    #[cfg(feature = "compat")]
    fn install_prepared_multi(
        &mut self,
        prepared: loader::PreparedMulti,
    ) -> Result<(), crate::Error> {
        self.install_built_multi_scripts(
            Some(&prepared.path),
            prepared.multi_engine,
            prepared.multi_notices,
        );
        self.apply_multi_metadata(&prepared.outputs, prepared.midi_ports);
        self.notices.extend(prepared.failed);
        let first_at = prepared.slots.first().map(|s| s.at);
        for slot in prepared.slots {
            if Some(slot.at) != first_at {
                self.supersede(Some(slot.at));
            }
            self.install_built(
                slot.at,
                slot.built,
                Some(slot.own),
                &crate::state::LiveSlots::default(),
                BTreeMap::new(),
            )?;
            if let Some(slot_bank) = self.banks.get_mut(slot.at) {
                *slot_bank = slot.bank;
            }
            if let Some(flag) = self.channels.has_bank.get(slot.at) {
                flag.store(
                    self.banks.get(slot.at).is_some_and(Option::is_some),
                    Ordering::Release,
                );
            }
            if let Some(mix) = self.part(slot.at).map(|p| p.mix) {
                self.set_mix(
                    slot.at,
                    Mix {
                        channel: slot.channel,
                        output: slot.output,
                        ..mix
                    },
                );
            }
        }
        Ok(())
    }

    /// Sets the multi whose multi script runs in front of the rack's parts.
    pub fn set_multi(&mut self, path: Option<&Path>) {
        if self.multi.as_deref() == path {
            return;
        }
        #[cfg(feature = "compat")]
        {
            if let Some(p) = path
                && self.background_loads()
            {
                self.multi = Some(p.to_owned());
                let _ = self.post_multi_scripts(p.to_owned());
                return;
            }
            let (engine, notices) = path.map_or_else(
                || (None, Vec::new()),
                |p| Self::read_multi_engine(self.rate, &mut self.store, p),
            );
            let _ = self.next_multi_gen();
            self.install_built_multi_scripts(path, engine, notices);
        }
        #[cfg(not(feature = "compat"))]
        {
            let _ = self.next_multi_gen();
            self.install_built_multi_scripts(path, None, Vec::new());
        }
    }

    /// Installs compiled KSP multi-script sources directly into the rack's multi slot
    /// (wired via [`kontra_engine::MultiBridge`] to real rack parts, buses, and auxes).
    #[cfg(feature = "compat")]
    pub fn set_multi_ksp(&mut self, sources: &[&str]) {
        let scripts = sources
            .iter()
            .enumerate()
            .map(|(i, src)| ir::Script {
                name: format!("multi-{i}"),
                slot: i,
                dialect: ir::Dialect::Ksp,
                source: (*src).to_owned(),
                saved: Vec::new(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            })
            .collect();
        self.install_multi_scripts(None, scripts);
    }

    #[cfg(feature = "compat")]
    fn multi_script_notices(diagnostics: Vec<ir::Diagnostic>) -> impl Iterator<Item = String> {
        diagnostics
            .into_iter()
            .map(|d| format!("multi {}: {}", d.feature, d.detail))
    }

    #[cfg(feature = "compat")]
    fn read_multi_engine(
        rate: u32,
        store: &mut Store,
        path: &Path,
    ) -> (Option<Box<Engine>>, Vec<String>) {
        match kontra_format_kontakt::multi_scripts_with_diagnostics(path) {
            Ok((scripts, diagnostics)) => {
                let (engine, mut notices) = Self::build_multi_engine(rate, store, scripts);
                notices.extend(
                    Self::multi_script_notices(diagnostics)
                        .map(|msg| format!("{}: {msg}", path.display())),
                );
                (engine, notices)
            }
            Err(e) => (None, vec![format!("multi script: {e}")]),
        }
    }

    #[cfg(feature = "compat")]
    pub(crate) fn build_multi_engine(
        rate: u32,
        store: &mut Store,
        scripts: Vec<ir::Script>,
    ) -> (Option<Box<Engine>>, Vec<String>) {
        if scripts.is_empty() {
            return (None, Vec::new());
        }
        let instrument = ir::Instrument {
            name: "Multi script".into(),
            scripts,
            ..ir::Instrument::DEFAULT
        };
        let loaded = crate::instrument::build(instrument, rate, store);
        let notices = loaded
            .diagnostics
            .iter()
            .filter(|d| d.impact == ir::Impact::Broken)
            .map(|d| format!("multi script: {}: {}", d.feature, d.detail))
            .collect();
        let mut engine = Engine::new(Arc::new(loaded.plan), store.client(), rate);
        requests::init_tables(&mut engine, &store.client());
        (Some(Box::new(engine)), notices)
    }

    pub(crate) fn install_built_multi_scripts(
        &mut self,
        path: Option<&Path>,
        engine: Option<Box<Engine>>,
        notices: Vec<String>,
    ) {
        self.multi = path.map(Path::to_owned);
        self.notices.extend(notices);
        self.send(Command::Multi(engine));
    }

    #[cfg(feature = "compat")]
    fn install_multi_scripts(&mut self, path: Option<&Path>, scripts: Vec<ir::Script>) {
        let (engine, notices) = Self::build_multi_engine(self.rate, &mut self.store, scripts);
        self.install_built_multi_scripts(path, engine, notices);
    }

    /// Updates known catalog instruments, libraries, and relink folders from `browser`.
    pub fn know(&mut self, browser: &crate::browser::Browser) {
        let changed = self.known.0 != browser.generation;
        if changed {
            self.known = (browser.generation, browser.instruments().into());
            self.libraries = browser.identities();
        }
        self.moved.clone_from(&browser.prefs.moved);
        kontra_format::set_moved(&self.moved);
        #[cfg_attr(not(feature = "compat"), allow(unused_mut))]
        let mut roots: Vec<PathBuf> = browser.roots().into_iter().map(|r| r.path).collect();
        #[cfg(feature = "compat")]
        for lib in &browser.catalog.libraries {
            if matches!(
                lib.format,
                kontra_library::Format::Toontrack | kontra_library::Format::Ample
            ) && lib.dir.is_dir()
                && !roots.contains(&lib.dir)
            {
                roots.push(lib.dir.clone());
            }
        }
        self.roots = Arc::new(roots);
        if changed && !self.awaiting.is_empty() {
            self.load_pending();
        }
    }

    /// Whether loads currently execute asynchronously on the background loader thread.
    #[must_use]
    pub fn has_background_loader(&self) -> bool {
        self.background_loads()
    }

    /// Registers a browser-initiated async load on `part` so its path is only
    /// emitted by [`Self::take_completed_recent`] if the load lands `Ok(())`.
    pub fn track_recent_load(&self, part: usize, path: PathBuf) {
        let mut pending = self
            .pending_recent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending.retain(|(p, _)| *p != part);
        pending.push((part, path));
    }

    /// Drains browser-initiated load paths that completed `Ok(())` since the last call.
    pub fn take_completed_recent(&self) -> Vec<PathBuf> {
        if self.in_flight() == 0 {
            let mut pending = self
                .pending_recent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            pending.clear();
        }
        let mut completed = self
            .completed_recent
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *completed)
    }

    pub fn take_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notices)
    }

    pub fn take_offer(&mut self, line: &str) -> Option<crate::relink::Offer> {
        let n = self.offers.iter().position(|o| o.line == line)?;
        Some(self.offers.remove(n))
    }

    /// Loads `path` with saved script values and recalled slot types/responses.
    ///
    /// # Errors
    /// As [`Rack::load`].
    pub fn load_saved(
        &mut self,
        part: usize,
        path: &Path,
        scripts: &[Vec<String>],
        slots: &crate::state::LiveSlots,
    ) -> Result<(), crate::Error> {
        self.load_saved_with_overrides(part, path, scripts, slots, BTreeMap::new())
    }

    /// [`Rack::load_saved`] translating with load-time options `overrides`
    /// (a drum kit's swaps), which the part keeps.
    pub(crate) fn load_saved_with_overrides(
        &mut self,
        part: usize,
        path: &Path,
        scripts: &[Vec<String>],
        slots: &crate::state::LiveSlots,
        overrides: BTreeMap<String, String>,
    ) -> Result<(), crate::Error> {
        check_part(part)?;
        if let Some(progress) = self.store.progress() {
            progress.begin();
        }
        if self.background_loads() {
            let mut job = loader::Job::new(part, path.to_owned());
            job.kind = loader::JobKind::LoadSaved {
                scripts: scripts.to_vec(),
                slots: slots.clone(),
                overrides,
            };
            return self.post(job);
        }
        let path = &crate::relink::resolve(&self.libraries, path, &[]);
        let mut instrument = crate::instrument::read_saved_with_roots(
            path,
            scripts,
            &self.known.1,
            &self.roots,
            &overrides,
        )?;
        for (script, saved) in instrument.scripts.iter_mut().zip(scripts) {
            script.saved.clone_from(saved);
        }
        instrument.recalled = false;
        self.load_built_with_overrides(part, instrument, Some(path.to_owned()), slots, overrides)
    }

    /// Each group's purge state for `part` as of the last [`Rack::tick`]; before
    /// its scripts were first read, as its plan was built (a restored part's
    /// saved state).
    #[must_use]
    pub fn saved_purges(&self, part: usize) -> Option<Vec<bool>> {
        let p = self.part(part)?;
        p.script
            .latest
            .as_deref()
            .and_then(crate::persist::Capture::purged_groups)
            .or_else(|| {
                let plan = p.plan.as_deref()?;
                Some(plan.groups.iter().map(|g| g.purged).collect())
            })
    }

    /// Each group's `[gain, pan, tune]` for `part` as of the last
    /// [`Rack::tick`], as [`Rack::saved_purges`] keeps its purges.
    #[must_use]
    pub fn saved_levels(&self, part: usize) -> Option<Vec<[f64; 3]>> {
        let p = self.part(part)?;
        p.script
            .latest
            .as_deref()
            .and_then(crate::persist::Capture::group_levels)
            .or_else(|| {
                let groups = &p.plan.as_deref()?.groups;
                let levels = groups.iter().map(|g| g.level);
                Some(
                    levels
                        .map(|l| [l.gain.into(), l.pan.into(), l.tune])
                        .collect(),
                )
            })
            // Saved at the f32 precision gain and pan live in, so a tune re-derived on
            // reload (last-bit float drift) saves the same text on every re-save.
            .map(|levels| {
                levels
                    .into_iter()
                    .map(|l| l.map(|x| f64::from(x as f32)))
                    .collect()
            })
    }

    /// Which of `part`'s groups take their round robin place because a script
    /// switched it on, as of the last [`Rack::tick`].
    #[must_use]
    pub fn saved_cycles(&self, part: usize) -> Option<Vec<bool>> {
        let p = self.part(part)?;
        match p.script.latest.as_deref() {
            Some(read) => read.group_cycles(),
            None => {
                let groups = &p.plan.as_deref()?.groups;
                let on: Vec<_> = groups.iter().map(|g| g.cycling == Some(true)).collect();
                on.contains(&true).then_some(on)
            }
        }
    }

    /// Saved script values for `part` as of the last [`Rack::tick`].
    #[must_use]
    pub fn saved_scripts(&self, part: usize) -> Vec<Vec<String>> {
        let Some(p) = self.part(part) else {
            return Vec::new();
        };
        p.script.saved()
    }

    /// Saves `part` as a Kontakt snapshot at `to`.
    ///
    /// # Errors
    /// When `part` did not load a Kontakt snapshot, or the save fails.
    pub fn save_snapshot(&self, part: usize, to: &Path) -> Result<(), crate::Error> {
        #[cfg(feature = "compat")]
        {
            let p = self.part(part);
            let from = p
                .and_then(|p| p.path.as_deref())
                .filter(|p| {
                    p.extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("nksn"))
                })
                .ok_or(crate::Error::NotSnapshotPart)?;
            let slots = p.map_or(&[][..], |p| &p.script.slots);
            let held: Vec<(usize, Vec<String>)> = slots
                .iter()
                .copied()
                .zip(self.saved_scripts(part))
                .collect();
            Ok(kontra_format_kontakt::save_snapshot(from, to, &held)?)
        }
        #[cfg(not(feature = "compat"))]
        {
            let _ = (part, to);
            Err(crate::Error::NotSnapshotPart)
        }
    }

    /// [`Rack::load`] for an instrument already read into the IR.
    ///
    /// # Errors
    /// When `part` is past the rack.
    pub fn load_ir(
        &mut self,
        part: usize,
        instrument: ir::Instrument,
        path: Option<PathBuf>,
    ) -> Result<(), crate::Error> {
        if let Some(slot_bank) = self.banks.get_mut(part) {
            *slot_bank = None;
        }
        if let Some(flag) = self.channels.has_bank.get(part) {
            flag.store(false, Ordering::Release);
        }
        self.load_built(part, instrument, path, &crate::state::LiveSlots::default())
    }

    fn load_built(
        &mut self,
        part: usize,
        instrument: ir::Instrument,
        path: Option<PathBuf>,
        slots: &crate::state::LiveSlots,
    ) -> Result<(), crate::Error> {
        self.load_built_with_overrides(part, instrument, path, slots, BTreeMap::new())
    }

    fn load_built_with_overrides(
        &mut self,
        part: usize,
        instrument: ir::Instrument,
        path: Option<PathBuf>,
        slots: &crate::state::LiveSlots,
        overrides: BTreeMap<String, String>,
    ) -> Result<(), crate::Error> {
        check_part(part)?;
        let built = Self::build_part(
            instrument,
            self.rate,
            &mut self.store,
            &self.moved,
            self.saves.as_deref(),
            &overrides,
        );
        self.install_built(part, built, path, slots, overrides)
    }

    /// Re-translates `part` with load-time option `option = value` (G6 `Binding::Rebuild`),
    /// preserving all mixer edits, effect slots, and stream-store resident samples.
    ///
    /// # Errors
    /// When `part` is out of range, has no source file, or re-translation fails.
    pub fn rebuild_option(
        &mut self,
        part: usize,
        option: String,
        value: String,
    ) -> Result<(), crate::Error> {
        check_part(part)?;
        let (path, scripts, slots, mut overrides) = {
            let Some(p) = self.part(part) else {
                return Ok(());
            };
            let Some(path) = p.path.clone().or_else(|| p.source.clone()) else {
                return Ok(());
            };
            (
                path,
                self.saved_scripts(part),
                p.slots(),
                p.load_overrides.clone(),
            )
        };
        overrides.insert(option, value);
        let resolved = crate::relink::resolve(&self.libraries, &path, &[]);
        let mut instrument = crate::instrument::read_saved_with_roots(
            &resolved,
            &scripts,
            &self.known.1,
            &self.roots,
            &overrides,
        )?;
        for (script, saved) in instrument.scripts.iter_mut().zip(&scripts) {
            script.saved.clone_from(saved);
        }
        instrument.recalled = false;
        self.load_built_with_overrides(part, instrument, Some(resolved), &slots, overrides)?;
        if let Some(p) = self.part_mut(part) {
            p.modified = true;
        }
        Ok(())
    }

    /// Reads `instrument`'s samples into `store` and compiles its scripts.
    pub(crate) fn build_part(
        mut instrument: ir::Instrument,
        rate: u32,
        store: &mut Store,
        moved: &[(PathBuf, PathBuf)],
        saves: Option<&Path>,
        overrides: &BTreeMap<String, String>,
    ) -> Built {
        crate::relink::apply(moved, &mut instrument);
        let own = picks::script_files(saves, instrument.source_path.as_deref());
        for s in instrument
            .scripts
            .iter_mut()
            .filter(|s| s.dialect == ir::Dialect::Lua)
        {
            s.data.extend(own.iter().cloned());
        }
        let saved = instrument.scripts.iter().map(|s| s.saved.clone()).collect();
        let source = instrument.source_path.clone();
        let slots = instrument.scripts.iter().map(|s| s.slot).collect();
        #[cfg(feature = "compat")]
        let waves = crate::ui::Waves::of(&instrument);
        #[cfg(feature = "compat")]
        let ample_face = (instrument.scripts.is_empty()
            && source.as_deref().is_some_and(is_ample_source))
        .then(|| crate::ui::ample::interface(&instrument, overrides));
        #[cfg(feature = "compat")]
        let is_toontrack = source
            .as_deref()
            .is_some_and(kontra_format_toontrack::format::is_preset);
        #[cfg(not(feature = "compat"))]
        let is_toontrack = false;
        #[cfg(feature = "compat")]
        let has_ample = ample_face.is_some();
        #[cfg(not(feature = "compat"))]
        let has_ample = false;
        let drum_kit_face = (instrument.scripts.is_empty()
            && !is_toontrack
            && !has_ample
            && crate::ui::drum_kit::is_drum_kit(&instrument))
        .then(|| crate::ui::drum_kit::from_instrument(&instrument));
        #[cfg(not(feature = "compat"))]
        let _ = overrides;
        let loaded = crate::instrument::build_with_saves(instrument, rate, store, saves);
        schedule_memory_trim();
        if let Some(heads) = store.take_heads() {
            let lanes = std::thread::available_parallelism().map_or(4, |n| n.get() * 3);
            let _ = std::thread::Builder::new()
                .name("kontra-heads".into())
                .spawn(move || heads.load(lanes));
        }
        if let Some(progress) = store.progress() {
            progress.set_stage(kontra_protocol::LoadStage::Interface as u8);
        }
        Built {
            tuning: crate::microtuning::preset_table(source.as_deref()),
            loaded,
            saved,
            source,
            slots,
            #[cfg(feature = "compat")]
            waves,
            #[cfg(feature = "compat")]
            ample_face,
            drum_kit_face,
            levels: Vec::new(),
            offers: None,
        }
    }

    /// Hands a [`Built`] instrument to `part`.
    fn install_built(
        &mut self,
        part: usize,
        built: Built,
        path: Option<PathBuf>,
        edits: &crate::state::LiveSlots,
        overrides: BTreeMap<String, String>,
    ) -> Result<(), crate::Error> {
        check_part(part)?;
        let Built {
            tuning,
            mut loaded,
            saved,
            source,
            slots,
            #[cfg(feature = "compat")]
            waves,
            #[cfg(feature = "compat")]
            ample_face,
            drum_kit_face,
            levels,
            offers,
        } = built;
        let tuning = tuning?;
        self.offers.retain(|o| o.part != part);
        let missing_offers = match offers {
            Some(precomputed) => precomputed,
            None => crate::relink::missing(&loaded.diagnostics)
                .into_iter()
                .map(|(summary, first)| {
                    let found = crate::relink::find(&self.roots, &first);
                    (summary, found)
                })
                .collect(),
        };
        for (summary, found) in missing_offers {
            self.notices
                .push(format!("part {} ({}): {summary}", part + 1, loaded.name));
            if let Some((from, to)) = found {
                let line = format!(
                    "part {} ({}): found at {}, use it?",
                    part + 1,
                    loaded.name,
                    to.display()
                );
                self.notices.push(line.clone());
                self.offers.push(crate::relink::Offer {
                    line,
                    part,
                    path: path.clone().unwrap_or_default(),
                    from,
                    to,
                });
            }
        }
        let clean_base = Arc::new(loaded.plan.clone());
        let crate::state::LiveSlots {
            types: slot_types,
            responses: slot_responses,
            mixer: edits,
        } = recall::put_slots(&mut loaded.plan, edits, self.rate);
        let saved_levels = levels.len() == loaded.plan.groups.len();
        let level_overrides = vec![saved_levels; loaded.plan.groups.len()];
        if saved_levels {
            for (group, &level) in loaded.plan.groups.iter_mut().zip(&levels) {
                group.level = level;
            }
        }
        let mut engine = Engine::new(Arc::new(loaded.plan), self.store.client(), self.rate);
        if let Some(table) = tuning {
            engine.set_microtuning(table);
        }
        // The scripts have initialised: one that always sets a level on load
        // (a mic it starts silent) would otherwise undo the saved one.
        engine.restore_group_levels(&levels);
        requests::init_tables(&mut engine, &self.store.client());
        let near = source.as_deref().or(path.as_deref());
        #[cfg(feature = "compat")]
        let (base_view, ui_diagnostics) = crate::view::View::of_with_diagnostics_preferring(
            &loaded.faces,
            &loaded.pages,
            &engine,
            near,
            loaded.preferred_container.as_deref(),
        );
        #[cfg(not(feature = "compat"))]
        let (base_view, ui_diagnostics) =
            crate::view::View::of_with_diagnostics(&loaded.pages, &engine, near);
        loaded.diagnostics.extend(ui_diagnostics);
        {
            let missing_init = loaded
                .missing_files
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            for missing in missing_init {
                loaded.diagnostics.push(ir::Diagnostic {
                    impact: ir::Impact::Audible,
                    feature: "missing script file".into(),
                    detail: missing,
                });
            }
        }
        #[cfg(feature = "compat")]
        let mut direct_macros = BTreeMap::new();
        #[cfg(feature = "compat")]
        let mut waves = waves;
        #[cfg(feature = "compat")]
        let view = base_view
            .or_else(|| {
                let preset = near.filter(|p| kontra_format_toontrack::format::is_preset(p))?;
                let tree =
                    crate::ui::toontrack::interface_with_roots(preset, &self.roots, &overrides)?;
                Some(crate::view::View::direct(tree))
            })
            .or_else(|| {
                let preset = near.filter(|p| kontra_format_uvi::is_uvi(p))?;
                let mp = kontra_format_uvi::load_macro_page(preset)?;
                for ctrl in &mp.controls {
                    if let Ok(id) = u16::try_from(ctrl.index) {
                        direct_macros.insert(id, ctrl.value as f32);
                        engine.set_macro(id, ctrl.value as f32);
                    }
                }
                let lib = std::cell::RefCell::new(crate::ui::Library::open(preset));
                let tree = crate::ui::lua::macro_page(&mp, &|p| lib.borrow_mut().meta(p));
                Some(crate::view::View::direct(tree))
            })
            .or_else(|| ample_face.map(crate::view::View::direct))
            .or_else(|| drum_kit_face.map(crate::view::View::direct))
            .map(|v| v.with_waves(std::mem::take(&mut waves)));
        #[cfg(not(feature = "compat"))]
        let view = base_view.or_else(|| drum_kit_face.map(crate::view::View::direct));
        let sounds = crate::sound::Sounds::new(self.rate, engine.group_sounds());
        let mixer = crate::mixer::Mixer::with_edits(engine.plan(), edits);
        let lua_runtimes = std::mem::take(&mut loaded.lua_runtimes);
        let lua_slot_samples = std::mem::take(&mut loaded.lua_slot_samples);
        let reload_dormant = std::mem::take(&mut loaded.reload_dormant);
        let format_tag =
            edit_bridge::detect_format_tag(path.as_deref().or(source.as_deref()), engine.plan());
        // Refine script `has_ui` with post-init `make_perfview` page state.
        let mut compiled_idx = 0usize;
        for st in &mut loaded.script_statuses {
            if st.compiled {
                if let Ok(at) = u8::try_from(compiled_idx)
                    && engine.page(at).is_some_and(|p| p.performance)
                {
                    st.has_ui = true;
                }
                compiled_idx += 1;
            }
        }
        let mut load_summary = loaded.load_summary;
        load_summary.format = format_tag.clone();
        load_summary.perfview_slots = view
            .as_ref()
            .map(|v| v.perf_slots().to_vec())
            .unwrap_or_default();
        let faults_frame = (view.as_ref().is_none_or(crate::view::View::is_direct)
            && !engine.plan().scripts.is_empty())
        .then(|| crate::view::LookFrame::faults_only(engine.plan().scripts.len()));
        let mut editor_state = crate::edit::PartEditorState::default();
        editor_state.init_for_load(format_tag, engine.plan().groups.len(), loaded.script_meta);
        for (context, diagnostics) in loaded
            .script_contexts
            .iter()
            .zip(&mut editor_state.script_diagnostics)
        {
            if let Some(error) = loaded
                .script_statuses
                .get(context.index)
                .and_then(|s| s.error.as_ref())
            {
                diagnostics.push((context.error_line, error.clone()));
            }
        }
        #[cfg(feature = "compat")]
        {
            editor_state.detached_waves = waves;
            editor_state.base_pedal = loaded.base_pedal;
            editor_state.active_ksp = loaded
                .script_contexts
                .iter_mut()
                .map(|c| c.active.take())
                .collect();
        }
        editor_state.active_lua = loaded
            .script_contexts
            .iter()
            .zip(&editor_state.script_sources)
            .zip(&engine.plan().scripts)
            .map(|((ctx, source), script)| {
                script.is_foreign().then(|| crate::edit::ActiveLua {
                    source: source.as_str().into(),
                    inputs: saved.get(ctx.index).map_or(&[][..], Vec::as_slice).into(),
                })
            })
            .collect();
        editor_state.script_contexts = loaded.script_contexts;
        let part_info = Part {
            source,
            preferred_container: loaded.preferred_container,
            recall: engine.recall_law(),
            view,
            sounds,
            mixer,
            slot_types,
            slot_responses,
            load_overrides: overrides,
            modified: false,
            named: named::Named::default(),
            editor_state,
            plan: Some(Arc::clone(engine.plan())),
            delays: None,
            path,
            name: loaded.name,
            diagnostics: loaded.diagnostics,
            #[cfg(feature = "compat")]
            faces: loaded.faces,
            mix: self.mix_of(part),
            solo: false,
            mute: false,
            note_length: false,
            script: ScriptState {
                tuning: tuning.map(Box::new),
                level_overrides,
                #[cfg(feature = "compat")]
                direct_macros,
                vars: loaded.persist,
                loaded: saved,
                slots,
                symbols: loaded.symbols,
                statuses: loaded.script_statuses,
                load_summary: Some(load_summary),
                missing_files: loaded.missing_files,
                #[cfg(feature = "compat")]
                resources: loaded.resources,
                faults_frame,
                ..ScriptState::default()
            },
        };
        let landed_path = part_info.path.clone();
        let base_source = part_info.source.clone();
        self.install_with_lua(
            part,
            Box::new(engine),
            part_info,
            lua_runtimes,
            lua_slot_samples,
            reload_dormant,
        );
        if let Some(landed) = landed_path {
            let mut pending = self
                .pending_recent
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(idx) = pending.iter().position(|(p, _)| *p == part) {
                let (_, tracked) = pending.remove(idx);
                let mut completed = self
                    .completed_recent
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                completed.push(if tracked.as_os_str().is_empty() {
                    landed
                } else {
                    tracked
                });
            }
        }
        if let Some(slot) = self.base_plans.get_mut(part) {
            *slot = Some((base_source, clean_base));
        }
        Ok(())
    }

    /// Hands a built engine to `part`; `info` is what the rack keeps of it.
    pub fn install(&mut self, part: usize, engine: Box<Engine>, info: Part) {
        self.install_with_lua(
            part,
            engine,
            info,
            Vec::new(),
            std::collections::HashMap::new(),
            std::collections::HashMap::new(),
        );
    }

    fn install_with_lua(
        &mut self,
        part: usize,
        mut engine: Box<Engine>,
        mut info: Part,
        lua_runtimes: Vec<(Arc<kontra_lua::RuntimeChannel>, String)>,
        lua_slot_samples: std::collections::HashMap<(u32, u16), (PathBuf, u64)>,
        reload_dormant: std::collections::HashMap<u32, kontra_engine::Dormant>,
    ) {
        let Some(slot) = self.parts.get_mut(part) else {
            return;
        };
        #[cfg(feature = "compat")]
        {
            if let Some(loaded) = info.path.as_deref() {
                for cached in &mut self.snapshot_bases {
                    if cached.as_deref().is_some_and(|b| b.path() == loaded) {
                        *cached = None;
                    }
                }
            }
            if let Some(cached) = self.snapshot_bases.get_mut(part)
                && cached
                    .as_deref()
                    .is_some_and(|b| info.source.as_deref() != Some(b.path()))
            {
                *cached = None;
            }
        }
        if let Some(base_slot) = self.base_plans.get_mut(part) {
            let keep = base_slot
                .as_ref()
                .is_some_and(|(src, _)| *src == info.source && src.is_some());
            if !keep {
                *base_slot = Some((info.source.clone(), Arc::clone(engine.plan())));
            }
        }
        if let Some(reload) = self.reload_dormant.get_mut(part) {
            *reload = reload_dormant;
        }
        if let Some(rt) = self.lua_runtime.get_mut(part) {
            if lua_runtimes.is_empty() {
                rt.reset();
            } else if let Some(flags) = self.channels.lua_midi_flags.get(part) {
                rt.attach(lua_runtimes, lua_slot_samples, Arc::clone(flags));
            }
        }
        self.generation += 1;
        info.script.generation = self.generation;
        info.script.mark_dirty();
        info.script.telemetry_needed = false;
        (info.script.ui_epoch_seen, info.script.persist_epoch_seen) = (0, 0);
        info.script.telemetry_epoch_seen = self
            .channels
            .telemetry_epochs
            .get(part)
            .map_or(0, |c| c.load(Ordering::Acquire));
        if info.editor_state.format_tag.is_empty() {
            info.editor_state.format_tag =
                edit_bridge::detect_format_tag(info.path.as_deref(), engine.plan());
        }
        if info.editor_state.group_mutes.len() < engine.plan().groups.len() {
            info.editor_state
                .group_mutes
                .resize(engine.plan().groups.len(), false);
            info.editor_state
                .group_solos
                .resize(engine.plan().groups.len(), false);
        }
        let script_count = engine.plan().scripts.len();
        notify_slot_load(&mut engine, part, &mut info.script);
        sync_runtime_evidence(&mut info.script, &engine);
        if info.view.as_ref().is_none_or(crate::view::View::is_direct)
            && script_count > 0
            && info.script.faults_frame.is_none()
        {
            info.script.faults_frame = Some(crate::view::LookFrame::faults_only(script_count));
        }
        let mut initial_frame = Box::new(kontra_engine::edit::EditFrame::for_plan(
            part,
            self.generation,
            self.rate,
            engine.plan(),
        ));
        engine.fill_edit_frame(&mut initial_frame);
        // Recompilation and undo restore this mix, including preset and load-script changes.
        info.editor_state.instrument_mix = initial_frame.instrument.into();
        let spare_frame = Box::new(kontra_engine::edit::EditFrame::for_plan(
            part,
            self.generation,
            self.rate,
            engine.plan(),
        ));
        info.editor_state.edit_frame = Some(initial_frame);
        info.editor_state.edit_spare = Some(spare_frame);
        info.editor_state.edit_epoch_seen = 0;
        info.editor_state.edit_dirty = false;
        info.editor_state.revision = info.editor_state.revision.wrapping_add(1);
        let (solo, mute, mix, note_length) = slot
            .as_ref()
            .map_or((info.solo, info.mute, info.mix, info.note_length), |p| {
                (p.solo, p.mute, p.mix, p.note_length)
            });
        engine.set_note_length(note_length);
        *slot = Some(Part {
            solo,
            mute,
            mix,
            note_length,
            ..info
        });
        let generation = self.generation;
        let muted = slot.as_ref().map_or_else(Vec::new, |p| p.mixer.muted());
        self.send(Command::Install {
            part,
            engine,
            mix: Mix {
                silent: self.silent(part),
                ..mix
            },
            generation,
        });
        // A fresh engine plays every bus: the mixer's mutes and solos again.
        for (bus, muted) in muted {
            self.send_coalesced(Command::BusMute {
                part,
                generation,
                ui_seq: 0,
                bus,
                muted,
            });
        }
        self.resend_mix();
        self.sync_cc_routes();
    }

    pub fn remove(&mut self, part: usize) {
        self.supersede(Some(part));
        if let Some(slot) = self.parts.get_mut(part) {
            let generation = slot.as_ref().map(|p| p.script.generation);
            *slot = None;
            #[cfg(feature = "compat")]
            if let Some(base) = self.snapshot_bases.get_mut(part) {
                *base = None;
            }
            if let Some(base) = self.base_plans.get_mut(part) {
                *base = None;
            }
            if let Some(reload) = self.reload_dormant.get_mut(part) {
                reload.clear();
            }
            if let Some(slot_bank) = self.banks.get_mut(part) {
                *slot_bank = None;
            }
            if let Some(flag) = self.channels.has_bank.get(part) {
                flag.store(false, Ordering::Release);
            }
            if let Some(flags) = self.channels.lua_midi_flags.get(part) {
                flags.store(0, Ordering::Release);
            }
            if let Some(rt) = self.lua_runtime.get_mut(part) {
                rt.reset();
            }
            if let Some(generation) = generation {
                self.send(Command::Remove { part, generation });
            }
            self.resend_mix();
            self.cc_bindings.retain(|b| b.part != part);
            if self
                .cc_learn_target
                .as_ref()
                .is_some_and(|t| t.part == part)
            {
                self.cancel_cc_learn();
            }
            self.sync_cc_routes();
        }
    }

    pub fn set_mix(&mut self, part: usize, mix: Mix) {
        if let Some(p) = self.part_mut(part) {
            p.mix = mix;
            self.console.ensure_visible(mix.output);
            self.resend_mix();
            self.coalesce_pending();
        }
    }

    /// Sets the instrument-level header tune offset in semitones (`-36.0..=36.0`),
    /// keeping `editor_state.instrument_mix.2` in sync and sending a coalesced
    /// [`kontra_engine::edit::LiveEdit::InstrumentMix`] to the audio engine.
    pub fn set_instrument_tune(&mut self, part: usize, tune: f32) {
        let tune = if tune.is_finite() {
            tune.clamp(-36.0, 36.0)
        } else {
            0.0
        };
        let Some((generation, gain, pan)) = self.part_mut(part).map(|p| {
            p.editor_state.instrument_mix.2 = tune;
            p.editor_state.edit_dirty = true;
            p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
            (
                p.script.generation,
                p.editor_state.instrument_mix.0,
                p.editor_state.instrument_mix.1,
            )
        }) else {
            return;
        };
        self.send_coalesced(Command::LiveEdit {
            part,
            generation,
            edit: kontra_engine::edit::LiveEdit::InstrumentMix {
                gain,
                pan,
                tune: f64::from(tune),
            },
        });
        self.request_edit_frame(part);
    }

    pub fn set_solo_mute(&mut self, part: usize, solo: bool, mute: bool) {
        if let Some(p) = self.part_mut(part) {
            (p.solo, p.mute) = (solo, mute);
            self.resend_mix();
            self.coalesce_pending();
        }
    }

    /// Switches play-only-for-note-length (forced 0-release) live on `part`.
    pub fn set_note_length(&mut self, part: usize, on: bool) {
        if let Some(p) = self.part_mut(part) {
            p.note_length = on;
            let generation = p.script.generation;
            self.send_coalesced(Command::NoteLength {
                part,
                generation,
                on,
            });
        }
    }

    /// Attaches a direct, script-free [`kontra_ui_model::Interface`] to `part`.
    pub fn set_interface(&mut self, part: usize, tree: kontra_ui_model::Interface) {
        if let Some(p) = self.part_mut(part) {
            let mut view = crate::view::View::direct(tree);
            view.revision = p.view.as_ref().map_or(1, |prev| prev.revision + 1);
            p.view = Some(view);
        }
    }

    pub fn control(
        &mut self,
        part: usize,
        widget: usize,
        cell: Option<u32>,
        value: f64,
        keys: UiModifiers,
    ) {
        self.control_with_seq(part, widget, cell, value, keys, 0);
    }

    /// Like [`Self::control`], stamping `ui_seq` for audio ACK tracking.
    pub fn control_with_seq(
        &mut self,
        part: usize,
        widget: usize,
        cell: Option<u32>,
        value: f64,
        keys: UiModifiers,
        ui_seq: u64,
    ) {
        self.control_mouse_with_seq(part, widget, cell, value, keys, ui_seq, 0);
    }

    /// A `ui_xy` control moved by the mouse, carrying the KSP
    /// `$NI_MOUSE_EVENT_TYPE` (1 down, 2 up, 3 drag) its callback reads.
    #[allow(clippy::too_many_arguments)]
    pub fn control_mouse_with_seq(
        &mut self,
        part: usize,
        widget: usize,
        cell: Option<u32>,
        value: f64,
        keys: UiModifiers,
        ui_seq: u64,
        mouse: u8,
    ) {
        let Some(p) = self.part_mut(part) else {
            return;
        };
        let generation = p.script.generation;
        let Some(view) = p.view.as_mut() else {
            return;
        };
        if cell.is_some()
            && view
                .tree()
                .widgets
                .get(widget)
                .is_some_and(|w| matches!(w.binding, kontra_ui_model::Binding::Param(_)))
        {
            return;
        }
        p.named.touch();
        p.script.mark_dirty();
        let (widget_name, kind_continuous) = view
            .tree()
            .widgets
            .get(widget)
            .map(|w| (w.name.clone(), widget_kind_is_continuous(&w.kind)))
            .unwrap_or((String::new(), false));
        // Button-down (`mouse == 1`) and button-up (`mouse == 2`) events on `ui_xy`
        // carry `$NI_MOUSE_EVENT_TYPE` and cursor-switch `$CONTROL_PAR_ACTIVE_INDEX`
        // transitions and must never be coalesced away by drag (`mouse == 3`) events.
        let continuous = kind_continuous && matches!(mouse, 0 | 3);
        if view.apply_direct_tab_switch(widget) {
            view.applied_seq = view.applied_seq.max(ui_seq);
        } else if let Some((cc, cc_val)) = view.apply_cc_value(widget, value) {
            view.applied_seq = view.applied_seq.max(ui_seq);
            p.modified = true;
            p.editor_state
                .record_direct_control(widget_name, widget, value);
            let ch = p.mix.channel.saturating_sub(1).min(15);
            self.send(Command::Play(Event::midi1(0xB0 | ch, cc, cc_val)));
        } else if let Some((scope, addr, physical)) = view.apply_param_value(widget, value) {
            view.applied_seq = view.applied_seq.max(ui_seq);
            p.modified = true;
            p.editor_state
                .record_direct_control(widget_name, widget, value);
            sync_param_to_sounds(&mut p.sounds, &mut p.editor_state, scope, addr, physical);
            self.set_param_with_seq(part, scope, addr, physical, ui_seq);
        } else if let Some((macro_id, macro_val)) = view.apply_direct_macro(widget, value) {
            view.applied_seq = view.applied_seq.max(ui_seq);
            p.modified = true;
            p.editor_state
                .record_direct_control(widget_name, widget, value);
            p.script.direct_macros.insert(macro_id, macro_val);
            self.send_coalesced(Command::SetMacro {
                part,
                generation,
                ui_seq,
                macro_id,
                value: macro_val,
            });
        } else if let Some(set) = view.tap_writes(widget, value) {
            p.modified |= set
                .iter()
                .any(|&(slot, id, _, _)| saves(&p.script.vars, slot, id));
            for (slot, id, cell, value) in set {
                self.send_coalesced(Command::Control {
                    part,
                    generation,
                    ui_seq,
                    slot,
                    id,
                    cell,
                    value,
                    keys,
                    continuous: false,
                    mouse: 0,
                });
            }
        } else if let Some((slot, n)) = view.widget(widget) {
            p.modified = true;
            self.send_coalesced(Command::Widget {
                part,
                generation,
                ui_seq,
                slot,
                n,
                value,
                cell,
                continuous,
                mouse,
            });
        } else if let Some((slot, id, value)) = view.control(widget, value) {
            p.modified |= saves(&p.script.vars, slot, id);
            self.send_coalesced(Command::Control {
                part,
                generation,
                ui_seq,
                slot,
                id,
                cell: cell.unwrap_or(0),
                value,
                keys,
                continuous,
                mouse,
            });
        }
    }

    pub fn double_tap_with_seq(
        &mut self,
        part: usize,
        widget: usize,
        position: [f64; 2],
        keys: kontra_ui_model::UiModifiers,
        ui_seq: u64,
    ) {
        let Some(p) = self.part_mut(part) else {
            return;
        };
        let generation = p.script.generation;
        let Some(view) = p.view.as_mut() else {
            return;
        };
        let Some(set) = view.double_tap(widget, position, keys) else {
            return;
        };
        if set.is_empty() {
            return;
        }
        p.named.touch();
        p.script.mark_dirty();
        p.modified |= set
            .iter()
            .any(|&(slot, id, _, _)| saves(&p.script.vars, slot, id));
        for (slot, id, cell, value) in set {
            self.send_coalesced(Command::Control {
                part,
                generation,
                ui_seq,
                slot,
                id,
                cell,
                value,
                keys,
                continuous: false,
                mouse: 0,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn drag_with_seq(
        &mut self,
        part: usize,
        widget: usize,
        phase: kontra_lua::nui::DragPhase,
        position: [f64; 2],
        start_position: [f64; 2],
        delta: [f64; 2],
        keys: kontra_ui_model::UiModifiers,
        ui_seq: u64,
    ) {
        let Some(p) = self.part_mut(part) else {
            return;
        };
        let generation = p.script.generation;
        let Some(view) = p.view.as_mut() else {
            return;
        };
        let Some(set) = view.drag(widget, phase, position, start_position, delta, keys) else {
            return;
        };
        if set.is_empty() {
            return;
        }
        p.named.touch();
        p.script.mark_dirty();
        p.modified |= set
            .iter()
            .any(|&(slot, id, _, _)| saves(&p.script.vars, slot, id));
        let continuous = phase == kontra_lua::nui::DragPhase::Update;
        for (slot, id, cell, value) in set {
            self.send_coalesced(Command::Control {
                part,
                generation,
                ui_seq,
                slot,
                id,
                cell,
                value,
                keys,
                continuous,
                mouse: 0,
            });
        }
    }

    /// Feeds live part + bus audio peaks into any active `native_ui` page meters.
    pub fn update_nui_meters(&mut self, meters: &Meters) {
        for (slot, p) in self.parts.iter_mut().enumerate() {
            let Some(p) = p.as_mut() else {
                continue;
            };
            let Some(view) = p.view.as_mut() else {
                continue;
            };
            let notes_mask = meters.active_notes.get(slot).copied().unwrap_or(0);
            let cc4 = meters.cc4.get(slot).copied().unwrap_or(0);
            let _ = view.sync_live_midi(notes_mask, cc4);
            if !view.has_nui_meters() {
                continue;
            }
            let out = meters.parts.get(slot).copied().unwrap_or_default();
            let buses = meters.buses.get(slot).into_iter().flatten().copied();
            let levels: Vec<[f64; 2]> = std::iter::once(out)
                .chain(buses)
                .map(|[l, r]| [f64::from(l), f64::from(r)])
                .collect();
            let near = p.source.as_deref().or(p.path.as_deref());
            let _ = view.set_meters(&levels, near);
        }
    }

    pub fn control_text(&mut self, part: usize, widget: usize, text: &str) {
        self.control_text_with_seq(part, widget, text, 0);
    }

    pub fn control_text_with_seq(&mut self, part: usize, widget: usize, text: &str, ui_seq: u64) {
        let Some(p) = self.part_mut(part) else {
            return;
        };
        let generation = p.script.generation;
        p.modified = true;
        p.named.touch();
        p.script.mark_dirty();
        let Some(view) = p.view.as_ref() else {
            return;
        };
        if let Some((slot, n)) = view.widget(widget) {
            let id = i32::try_from(n).unwrap_or(i32::MAX);
            self.send_coalesced(Command::ControlText {
                part,
                generation,
                ui_seq,
                slot,
                id,
                cell: None,
                text: Box::new(kontra_engine::Text::from_str_cut(text).0),
            });
            return;
        }
        let Some((slot, id, _)) = view.control(widget, 0.) else {
            return;
        };
        let w = view.tree().widgets.get(widget);
        let picker =
            w.is_some_and(|w| matches!(w.kind, kontra_ui_model::Kind::FileSelector { .. }));
        #[cfg(feature = "compat")]
        let cell = p
            .faces
            .get(usize::from(slot))
            .and_then(Option::as_ref)
            .zip(w)
            .and_then(|(f, w)| f.text_cell(&w.name));
        #[cfg(not(feature = "compat"))]
        let cell: Option<u32> = None;
        if cell.is_none() && !picker {
            return;
        }
        self.send_coalesced(Command::ControlText {
            part,
            generation,
            ui_seq,
            slot,
            id,
            cell,
            text: Box::new(kontra_engine::Text::from_str_cut(text).0),
        });
    }

    pub fn control_drop(
        &mut self,
        part: usize,
        widget: usize,
        (drop, over): (bool, bool),
        items: &[(u8, String)],
    ) {
        let Some(p) = self.part_mut(part) else {
            return;
        };
        let generation = p.script.generation;
        let Some((slot, id, _)) = p.view.as_ref().and_then(|v| v.control(widget, 0.)) else {
            return;
        };
        let mut fits = Vec::with_capacity(items.len());
        for (kind, path) in items {
            match kontra_engine::Text::from_str_cut(path) {
                (text, false) => fits.push((*kind, Box::new(text))),
                (_, true) => p.diagnostics.push(ir::Diagnostic {
                    impact: ir::Impact::Cosmetic,
                    feature: "dropped file".into(),
                    detail: format!("path too long for a script, left out: {path}"),
                }),
            }
        }
        if fits.is_empty() && !items.is_empty() {
            return;
        }
        p.script.mark_dirty();
        for (i, (kind, text)) in fits.into_iter().enumerate() {
            self.send(Command::DropItem {
                part,
                generation,
                kind,
                first: i == 0,
                text,
            });
        }
        self.send(Command::ControlDrop {
            part,
            generation,
            slot,
            id,
            drop,
            over,
        });
    }

    pub fn set_sound(
        &mut self,
        part: usize,
        group: Option<usize>,
        param: crate::sound::Param,
        value: f64,
    ) {
        if !value.is_finite() {
            return;
        }
        let Some(p) = self.part_mut(part) else {
            return;
        };
        let generation = p.script.generation;
        let groups = group.map_or(0..p.sounds.len(), |g| g..g + 1);
        let edits: Vec<_> = groups
            .filter_map(|g| Some((g, p.sounds.set(g, param, value)?)))
            .collect();
        if !edits.is_empty() {
            p.modified = true;
            p.editor_state.record_sound_edit(group, param, value);
        }
        for (group, (envelope, insert)) in edits {
            self.send_coalesced(Command::Sound {
                part,
                generation,
                group,
                envelope,
                insert: Box::new(insert),
            });
        }
    }

    pub fn set_param(&mut self, part: usize, scope: ir::Scope, addr: ir::ParamAddr, value: f32) {
        self.set_param_with_seq(part, scope, addr, value, 0);
    }

    pub fn set_param_with_seq(
        &mut self,
        part: usize,
        scope: ir::Scope,
        addr: ir::ParamAddr,
        value: f32,
        ui_seq: u64,
    ) {
        let Some(generation) = self.part_generation(part) else {
            return;
        };
        if let Some(Some(p)) = self.parts.get_mut(part)
            && p.mixer.note_param(scope, addr, value)
        {
            p.modified = true;
        }
        self.send_coalesced(Command::SetParam {
            part,
            generation,
            ui_seq,
            scope,
            addr,
            value,
        });
    }

    pub fn set_bus_mute(&mut self, part: usize, bus: u16, muted: bool) {
        self.set_bus_mute_with_seq(part, bus, muted, 0);
    }

    pub fn set_bus_mute_with_seq(&mut self, part: usize, bus: u16, muted: bool, ui_seq: u64) {
        let Some(generation) = self.part_generation(part) else {
            return;
        };
        let updates = self
            .parts
            .get_mut(part)
            .and_then(Option::as_mut)
            .map_or_else(Vec::new, |p| {
                p.modified = true;
                p.mixer.set_mute(bus, muted)
            });
        for (bus, effective_mute) in updates {
            self.send_coalesced(Command::BusMute {
                part,
                generation,
                ui_seq,
                bus,
                muted: effective_mute,
            });
        }
    }

    pub fn set_bus_solo(&mut self, part: usize, bus: u16, solo: bool) {
        self.set_bus_solo_with_seq(part, bus, solo, 0);
    }

    pub fn set_bus_solo_with_seq(&mut self, part: usize, bus: u16, solo: bool, ui_seq: u64) {
        let Some(generation) = self.part_generation(part) else {
            return;
        };
        let updates = self
            .parts
            .get_mut(part)
            .and_then(Option::as_mut)
            .map_or_else(Vec::new, |p| {
                p.modified = true;
                p.mixer.set_solo(bus, solo)
            });
        for (bus, effective_mute) in updates {
            self.send_coalesced(Command::BusMute {
                part,
                generation,
                ui_seq,
                bus,
                muted: effective_mute,
            });
        }
    }

    /// A mixer's in-place edit of slot `slot` of `rack` (bypass, or an
    /// instrument send level): no script, so every format's racks take it.
    pub fn edit_slot(
        &mut self,
        part: usize,
        rack: kontra_protocol::mixer::MixerRack,
        slot: u8,
        edit: kontra_protocol::mixer::SlotEdit,
        ui_seq: u64,
    ) {
        let (Some(generation), Some(at)) =
            (self.part_generation(part), crate::mixer::rack_at(rack))
        else {
            return;
        };
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.mixer.edit_slot(rack, slot, edit);
            if let kontra_protocol::mixer::SlotEdit::Param { param, norm } = edit
                && let Some(plan_arc) = p.plan.as_mut()
            {
                let plan = Arc::make_mut(plan_arc);
                if let Some(Some(effect)) = plan.slot_mut(at, slot)
                    && kontra_engine::edit::apply_effect_param_norm(effect, param, norm).is_some()
                {
                    let params = crate::channel_mixer::reflect_slot_params(effect);
                    p.mixer.refresh_slot_params(rack, slot, params);
                }
            }
            p.modified = true;
        }
        if let ir::RackAt::Group(g) = at {
            self.rebuild_group(part, g, None);
            return;
        }
        self.send_coalesced(Command::SlotEdit {
            part,
            generation,
            ui_seq,
            at,
            slot,
            edit,
        });
    }

    /// Replaces slot `slot` of `rack` with neutral kind `ty` (an index into
    /// [`crate::kinds::all`], as [`kontra_protocol::mixer::SlotChoice::ty`]
    /// gives it), or empties it (`None`). The same kinds serve every format.
    /// The unit is built here, off the audio thread, and swapped in between
    /// blocks; the swap is saved with the part as a mixer edit.
    pub fn swap_slot(
        &mut self,
        part: usize,
        rack: kontra_protocol::mixer::MixerRack,
        slot: u8,
        ty: Option<u16>,
    ) {
        let (Some(generation), Some(at)) =
            (self.part_generation(part), crate::mixer::rack_at(rack))
        else {
            return;
        };
        let kind = match ty {
            Some(ty) => match crate::kinds::all().get(usize::from(ty)) {
                Some(k) => Some(k.name),
                None => return,
            },
            None => None,
        };
        let effect = kind.and_then(|k| crate::kinds::unit(k, at));
        let rate = self.rate;
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        let appends = (p.plan.as_deref()).is_some_and(|plan| crate::mixer::appends(plan, at, slot));
        if appends && kind.is_none() {
            return;
        }
        p.mixer.swap_slot(rack, slot, kind.map(str::to_owned));
        p.modified = true;
        if appends {
            self.append_slot(part, at);
            return;
        }
        // What a script loaded into the slot goes with what it held.
        p.slot_types.retain(|&(a, s, _)| (a, s) != (at, slot));
        p.slot_responses.retain(|&(a, s, _)| (a, s) != (at, slot));
        if let ir::RackAt::Group(g) = at {
            self.rebuild_group(part, g, Some((slot, effect)));
            return;
        }
        let plan = p.plan.clone();
        let request = EffectRequest {
            at,
            slot,
            ty: None,
            effect,
            response: None,
            script: 0,
            id: 0,
            epoch: 0,
        };
        let unit = Prepared::new(request, plan.as_deref(), rate);
        self.send(Command::Effect {
            part,
            generation,
            unit: Box::new(Some(unit)),
        });
    }

    /// Plays IR bus `bus` on stem `output` (0 the main) while the part plays.
    /// The graph its plan lowers to is built here, off the audio thread, and
    /// swapped in with the plan; the engine fades the bus out and back in
    /// around the swap. The route is saved with the part as a mixer edit. A
    /// patch whose own graph routes its buses keeps it (no stems offered).
    pub fn route_bus(&mut self, part: usize, bus: u16, output: u8) {
        let Some(generation) = self.part_generation(part) else {
            return;
        };
        let rate = self.rate;
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        if output >= p.mixer.model().stems {
            return;
        }
        let base_out = usize::from(p.mix.output);
        if base_out + usize::from(output) >= OUTPUTS {
            return;
        }
        let Some(mut plan) = p.plan.as_deref().cloned() else {
            return;
        };
        let b = usize::from(bus);
        if plan.buses.get(b).is_none_or(|x| {
            x.output == output || matches!(x.output, ir::Bus::DIRECT_MAIN | ir::Bus::BYPASS_INSERTS)
        }) {
            return;
        }
        let dest_channel = p.mix.output.saturating_add(output);
        p.mixer.route(bus, output);
        p.modified = true;
        crate::mixer::put(&mut plan, p.mixer.edits());
        let racks =
            kontra_engine::PreparedRacks::build(&plan, rate, false, &[], &[]).route(&plan, rate, b);
        let plan = Arc::new(plan);
        p.plan = Some(Arc::clone(&plan));
        self.console.ensure_visible(dest_channel);
        self.send_plan_swap(part, generation, plan, Box::default(), Some(racks));
    }

    /// Sequentially assigns `part`'s sub-buses (`bus > 0`, `to_main == true`,
    /// non-sentinel) to consecutive output stems starting at stem `1`, keeping
    /// Bus 0 on stem `0` (preserving instrument rack/sends/main/output). When
    /// `skip_aux` is true, `StripKind::Aux` return buses are left unchanged.
    /// Executes as one atomic batched `Reroute` swap and reveals every mapped
    /// console channel. Returns the number of buses moved.
    pub fn auto_assign_buses(&mut self, part: usize, skip_aux: bool) -> usize {
        let Some(generation) = self.part_generation(part) else {
            return 0;
        };
        let rate = self.rate;
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return 0;
        };
        let stems = p.mixer.model().stems;
        if stems <= 1 {
            return 0;
        }
        let base_out = usize::from(p.mix.output);
        let Some(mut plan) = p.plan.as_deref().cloned() else {
            return 0;
        };
        let mut next_stem: u8 = 1;
        let mut pairs: Vec<(u16, u8)> = Vec::new();
        let mut moved: Vec<usize> = Vec::new();
        let mut reveal: Vec<u8> = Vec::new();
        for (b, bus) in plan.buses.iter().enumerate().skip(1) {
            if !bus.to_main || matches!(bus.output, ir::Bus::DIRECT_MAIN | ir::Bus::BYPASS_INSERTS)
            {
                continue;
            }
            let Ok(bus_u16) = u16::try_from(b) else {
                break;
            };
            if skip_aux
                && p.mixer.model().strips.iter().any(|s| {
                    s.bus == Some(bus_u16) && s.kind == kontra_protocol::mixer::StripKind::Aux
                })
            {
                continue;
            }
            if next_stem >= stems || base_out + usize::from(next_stem) >= OUTPUTS {
                break;
            }
            reveal.push(p.mix.output.saturating_add(next_stem));
            if bus.output != next_stem {
                pairs.push((bus_u16, next_stem));
                moved.push(b);
            }
            next_stem = next_stem.saturating_add(1);
        }
        for ch in reveal {
            self.console.ensure_visible(ch);
        }
        if moved.is_empty() {
            return 0;
        }
        let count = moved.len();
        p.mixer.route_many(&pairs);
        p.modified = true;
        crate::mixer::put(&mut plan, p.mixer.edits());
        let racks = kontra_engine::PreparedRacks::build(&plan, rate, false, &[], &[])
            .route_many(&plan, rate, &moved);
        let plan = Arc::new(plan);
        p.plan = Some(Arc::clone(&plan));
        self.send_plan_swap(part, generation, plan, Box::default(), Some(racks));
        count
    }

    /// Resets all non-sentinel sub-buses (`bus > 0`) of `part` back to stem `0`
    /// in a single atomic batched `Reroute` swap. Returns the count moved.
    pub fn reset_bus_outputs(&mut self, part: usize) -> usize {
        let Some(generation) = self.part_generation(part) else {
            return 0;
        };
        let rate = self.rate;
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return 0;
        };
        if p.mixer.model().stems <= 1 {
            return 0;
        }
        let Some(mut plan) = p.plan.as_deref().cloned() else {
            return 0;
        };
        let mut pairs: Vec<(u16, u8)> = Vec::new();
        let mut moved: Vec<usize> = Vec::new();
        for (b, bus) in plan.buses.iter().enumerate().skip(1) {
            if !bus.to_main
                || matches!(bus.output, ir::Bus::DIRECT_MAIN | ir::Bus::BYPASS_INSERTS)
                || bus.output == 0
            {
                continue;
            }
            if let Ok(bus_u16) = u16::try_from(b) {
                pairs.push((bus_u16, 0));
                moved.push(b);
            }
        }
        if moved.is_empty() {
            return 0;
        }
        let count = moved.len();
        p.mixer.route_many(&pairs);
        p.modified = true;
        crate::mixer::put(&mut plan, p.mixer.edits());
        let racks = kontra_engine::PreparedRacks::build(&plan, rate, false, &[], &[])
            .route_many(&plan, rate, &moved);
        let plan = Arc::new(plan);
        p.plan = Some(Arc::clone(&plan));
        self.send_plan_swap(part, generation, plan, Box::default(), Some(racks));
        count
    }

    /// Sets mono-collapse (`0.5 * (L + R)` pre-rack) vs stereo on IR bus `bus`
    /// with zero audio-thread allocation and no plan rebuild.
    pub fn set_bus_mode(&mut self, part: usize, bus: u16, mono: bool) {
        self.set_bus_mode_with_seq(part, bus, mono, 0);
    }

    pub fn set_bus_mode_with_seq(&mut self, part: usize, bus: u16, mono: bool, ui_seq: u64) {
        let Some(generation) = self.part_generation(part) else {
            return;
        };
        let b = usize::from(bus);
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        let Some(plan_ref) = p.plan.as_deref() else {
            return;
        };
        if plan_ref.buses.get(b).is_none() {
            return;
        }
        let mut plan = plan_ref.clone();
        p.mixer.set_mode(bus, mono);
        p.modified = true;
        if let Some(pb) = plan.buses.get_mut(b) {
            pb.mono = mono;
        }
        p.plan = Some(Arc::new(plan));
        self.send_coalesced(Command::BusMono {
            part,
            generation,
            ui_seq,
            bus: b,
            mono,
        });
    }

    /// The player added an effect past the end of rack `at`: the engine's
    /// racks have a fixed slot count, so the rack is built again here, off
    /// the audio thread, from the part's plan with the mixer's edits put in
    /// (which grow it, [`crate::mixer::put`]), and swapped in between blocks
    /// with the plan.
    fn append_slot(&mut self, part: usize, at: ir::RackAt) {
        let Some(generation) = self.part_generation(part) else {
            return;
        };
        let rate = self.rate;
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        let Some(mut plan) = p.plan.as_deref().cloned() else {
            return;
        };
        crate::mixer::put(&mut plan, p.mixer.edits());
        let build = |program, buses: &[usize]| {
            kontra_engine::PreparedRacks::build(&plan, rate, program, buses, &[])
        };
        let racks = match at {
            ir::RackAt::Inserts => build(true, &[]),
            ir::RackAt::MainBus => build(false, &[0]),
            ir::RackAt::Bus(b) => build(false, &[usize::from(b) + 1]),
            ir::RackAt::Group(_) | ir::RackAt::Main | ir::RackAt::Sends => return,
        };
        let plan = Arc::new(plan);
        // The model shows the new slot and room for one more.
        p.mixer.refresh(&plan);
        p.plan = Some(Arc::clone(&plan));
        self.send_plan_swap(part, generation, plan, Box::default(), Some(racks));
    }

    /// Group `g`'s chain is run by every voice of it, so it has no slot to
    /// edit in place: its racks are built again here, off the audio thread,
    /// from the part's plan with the mixer's edits put in (and slot `slot`
    /// holding `effect` for a swap), and swapped in between blocks with the
    /// plan, as a script's plan edit is.
    fn rebuild_group(&mut self, part: usize, g: u32, swap: Option<(u8, Option<ir::Effect>)>) {
        let (Some(generation), Ok(group)) = (self.part_generation(part), usize::try_from(g)) else {
            return;
        };
        let rate = self.rate;
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        let Some(mut plan) = p.plan.as_deref().cloned() else {
            return;
        };
        if let Some((slot, effect)) = swap
            && let Some(s) = plan.slot_mut(ir::RackAt::Group(g), slot)
        {
            *s = effect;
        }
        crate::mixer::put(&mut plan, p.mixer.edits());
        let racks = kontra_engine::PreparedRacks::build(&plan, rate, false, &[], &[group]);
        let plan = Arc::new(plan);
        p.plan = Some(Arc::clone(&plan));
        self.send_plan_swap(part, generation, plan, Box::default(), Some(racks));
    }

    pub fn set_master(&mut self, gain: f32) {
        self.send_coalesced(Command::Master(gain));
    }

    /// Monotonic revision of the rack console mixer (`Ch 1`..`Ch 16` + `Master`).
    #[must_use]
    pub fn console_revision(&self) -> u64 {
        self.console.revision
    }

    /// Snapshot of the rack console mixer for the UI.
    #[must_use]
    pub fn console_mixer(&self) -> kontra_protocol::mixer::ConsoleMixer {
        self.console.snapshot()
    }

    /// Reveals the next hidden mixer channel (`Ch 2`..`Ch 16`), returning its 0-based index.
    pub fn add_console_channel(&mut self) -> Option<u8> {
        self.console.add_channel()
    }

    fn send_console_mix(&mut self, u: crate::channel_mixer::ChannelMixUpdate) {
        self.send_coalesced(Command::ConsoleMix {
            channel: u.channel,
            gain: u.gain,
            pan: u.pan,
            silent: u.silent,
            route: u.route,
            mode: u.mode,
        });
    }

    /// Hides and resets mixer channel `channel` (`channel > 0`).
    pub fn remove_console_channel(&mut self, channel: u8) {
        if let Some((updates, rack)) = self.console.remove_channel(channel) {
            for u in updates {
                self.send_console_mix(u);
            }
            self.send(Command::ConsoleFxSwap {
                target: kontra_protocol::mixer::ConsoleTarget::Channel(channel),
                rack,
            });
        }
    }

    /// Sets volume (dB) on rack mixer channel `channel`.
    pub fn set_console_volume(&mut self, channel: u8, db: f32) {
        if let Some(u) = self.console.set_volume(channel, db) {
            self.send_console_mix(u);
        }
    }

    /// Sets stereo pan (`-1..=1`) on rack mixer channel `channel`.
    pub fn set_console_pan(&mut self, channel: u8, pan: f32) {
        if let Some(u) = self.console.set_pan(channel, pan) {
            self.send_console_mix(u);
        }
    }

    /// Sets mute on rack mixer channel `channel`.
    pub fn set_console_mute(&mut self, channel: u8, mute: bool) {
        for u in self.console.set_mute(channel, mute) {
            self.send_console_mix(u);
        }
    }

    /// Sets solo on rack mixer channel `channel` (resolving solo-in-place across channels).
    pub fn set_console_solo(&mut self, channel: u8, solo: bool) {
        for u in self.console.set_solo(channel, solo) {
            self.send_console_mix(u);
        }
    }

    /// Sets routing destination (`Direct` vs `Master`) on rack mixer channel `channel`.
    pub fn set_console_route(&mut self, channel: u8, route: kontra_protocol::mixer::ChannelRoute) {
        if let Some(u) = self.console.set_route(channel, route) {
            self.send_console_mix(u);
        }
    }

    /// Sets mono/stereo processing mode on rack mixer channel `channel`.
    pub fn set_console_mode(&mut self, channel: u8, mode: kontra_protocol::mixer::ChannelMode) {
        if let Some(u) = self.console.set_mode(channel, mode) {
            self.send_console_mix(u);
        }
    }

    /// Inserts, replaces, or removes (`ty == None`) an FX slot on a console channel or Master.
    pub fn swap_console_fx(
        &mut self,
        target: kontra_protocol::mixer::ConsoleTarget,
        slot: u8,
        ty: Option<u16>,
    ) {
        let rate = self.rate;
        if let Some(rack) = self.console.swap_fx(target, slot, ty, rate) {
            self.send(Command::ConsoleFxSwap { target, rack });
        }
    }

    /// Toggles bypass on an FX slot of a console channel or Master (zero audio-thread alloc).
    pub fn set_console_fx_bypass(
        &mut self,
        target: kontra_protocol::mixer::ConsoleTarget,
        slot: u8,
        bypassed: bool,
    ) {
        if self.console.set_fx_bypass(target, slot, bypassed) {
            self.send_coalesced(Command::ConsoleFxBypass {
                target,
                slot,
                bypassed,
            });
        }
    }

    /// Sets a normalized DSP parameter (`0..=1`) on an FX slot of a console channel or Master.
    pub fn set_console_fx_param(
        &mut self,
        target: kontra_protocol::mixer::ConsoleTarget,
        slot: u8,
        param: u16,
        norm: f32,
    ) {
        if self.console.set_fx_param(target, slot, param, norm) {
            self.send_coalesced(Command::ConsoleFxParam {
                target,
                slot,
                param,
                norm,
            });
        }
    }

    /// Sets the host-active output stereo pair bitmask (`bit i` = `st.(i+1)` active).
    pub fn set_active_outputs(&mut self, mask: u16) {
        self.send_coalesced(Command::ActiveOutputs(mask));
    }

    pub(crate) fn save_console(
        &self,
    ) -> (
        Vec<crate::state::SavedConsoleChannel>,
        Option<crate::state::SavedConsoleChannel>,
    ) {
        self.console.to_saved()
    }

    pub(crate) fn restore_console(
        &mut self,
        channels: &[crate::state::SavedConsoleChannel],
        master: Option<&crate::state::SavedConsoleChannel>,
    ) {
        self.console.restore(channels, master);
        let rate = self.rate;
        for u in self.console.all_mix_updates() {
            self.send_console_mix(u);
        }
        for i in 0..OUTPUTS {
            let target = kontra_protocol::mixer::ConsoleTarget::Channel(i as u8);
            let rack = self.console.build_rack(target, rate);
            self.send(Command::ConsoleFxSwap { target, rack });
        }
        let target = kontra_protocol::mixer::ConsoleTarget::Master;
        let rack = self.console.build_rack(target, rate);
        self.send(Command::ConsoleFxSwap { target, rack });
    }

    pub fn set_tempo(&mut self, bpm: f32) {
        self.send_coalesced(Command::Tempo(bpm));
    }

    pub fn panic(&mut self) {
        self.send(Command::Panic);
    }

    pub fn play(&mut self, event: Event) {
        if self.interfaces == Interfaces::Shown {
            for p in self.parts.iter_mut().flatten() {
                if !p.script.statuses.is_empty() {
                    p.script.look_needed = true;
                    p.script.play_follow_up = true;
                }
            }
        }
        self.send_coalesced(Command::Play(event));
    }

    pub fn play_part(&mut self, part: usize, event: Event) {
        if let Some(Some(p)) = self.parts.get_mut(part)
            && !p.script.statuses.is_empty()
            && matches!(event, Event::NoteOn { .. } | Event::NoteOff(_))
        {
            p.script.look_needed = true;
            p.script.play_follow_up = true;
        }
        self.send_coalesced(Command::PlayPart(part, event));
    }

    pub fn set_control(&mut self, part: usize, slot: u8, id: i32, value: i64) {
        let Some(p) = self.part_mut(part) else {
            return;
        };
        let generation = p.script.generation;
        p.script.mark_dirty();
        self.send_coalesced(Command::Control {
            part,
            generation,
            ui_seq: 0,
            slot,
            id,
            cell: 0,
            value,
            keys: UiModifiers::default(),
            continuous: false,
            mouse: 0,
        });
    }

    pub fn set_saves(&mut self, root: PathBuf) {
        self.saves = Some(root);
    }

    pub fn show_interfaces(&mut self, interfaces: Interfaces) {
        if self.interfaces != Interfaces::Shown && interfaces == Interfaces::Shown {
            for p in self.parts.iter_mut().flatten() {
                p.script.look_needed = true;
            }
        }
        self.interfaces = interfaces;
        self.channels
            .interfaces_shown
            .store(interfaces == Interfaces::Shown, Ordering::Release);
    }

    /// Frees what the audio thread let go of and resends refused commands.
    pub fn tick(&mut self) {
        let mut dropped_engines = 0usize;
        while let Some(retired) = self.channels.retired.recv() {
            drop(retired);
            dropped_engines += 1;
        }
        if dropped_engines > 0 {
            schedule_memory_trim();
        }
        macro_rules! drain_drop {
            ($($ring:expr),+ $(,)?) => {
                $(while $ring.recv().is_some() {})+
            };
        }
        drain_drop!(
            self.channels.units,
            self.channels.sounds,
            self.channels.typed
        );
        while let Some(recalling) = self.channels.recalled.recv() {
            self.recalled(*recalling);
        }
        while let Some((part, program)) = self.channels.program_changes.recv() {
            let _ = self.select_bank_program(part, program);
        }
        while let Some((cc, _ch)) = self.channels.cc_learned.recv() {
            self.complete_cc_learn(cc);
        }
        self.files();
        self.native_ready();
        self.script_requests();
        self.pump_edit_frames();
        let show_ui = self.interfaces == Interfaces::Shown;
        while let Some(mut frame) = self.channels.looks.recv() {
            let Some(p) = self.part_mut(frame.part) else {
                continue;
            };
            let current_gen = p.script.generation == frame.generation;
            if current_gen {
                if !frame.script_faults.is_empty() {
                    update_runtime_faults(&mut p.script, &frame.script_faults);
                }
                p.script.runtime_gaps = frame.runtime_gaps.clone();
                p.script.telemetry_epoch_seen =
                    p.script.telemetry_epoch_seen.max(frame.telemetry_epoch);
            }
            let viewless = p.view.as_ref().is_none_or(crate::view::View::is_direct);
            if viewless {
                if current_gen {
                    if show_ui {
                        p.script.ui_epoch_seen = p.script.ui_epoch_seen.max(frame.ui_epoch);
                        if std::mem::take(&mut p.script.play_follow_up) {
                            p.script.look_needed = true;
                        }
                    }
                    p.script.faults_frame = Some(frame);
                } else if p.script.faults_frame.is_none() {
                    let scripts = p.plan.as_ref().map_or(0, |pl| pl.scripts.len());
                    frame.ensure_script_slots(scripts);
                    frame.telemetry_only = true;
                    p.script.faults_frame = Some(frame);
                }
                continue;
            }
            if frame.faults_only {
                // The newly loaded instrument owns a complete view and its
                // own frame, possibly already in flight on the audio thread.
                continue;
            }
            if frame.telemetry_only {
                let scripts = p.plan.as_ref().map_or(0, |pl| pl.scripts.len());
                if !current_gen {
                    frame.ensure_script_slots(scripts);
                }
                if let Some(view) = p.view.as_mut() {
                    view.return_frame(frame);
                }
                continue;
            }
            let Some(view) = p.view.as_mut() else {
                continue;
            };
            if current_gen {
                let whole = frame.is_whole();
                let ui_epoch = frame.ui_epoch;
                #[cfg(feature = "compat")]
                let resync = {
                    let near = p.source.as_deref().or(p.path.as_deref());
                    view.refresh(&p.faces, near, frame)
                };
                #[cfg(not(feature = "compat"))]
                let resync = view.refresh(frame);
                let new_diags = view.take_diagnostics();
                if !new_diags.is_empty() {
                    p.diagnostics.extend(new_diags);
                }
                if whole {
                    p.script.ui_epoch_seen = p.script.ui_epoch_seen.max(ui_epoch);
                }
                if !whole || resync || std::mem::take(&mut p.script.play_follow_up) {
                    p.script.look_needed = true;
                }
                p.named.look(view.tree());
            } else if view.frame.is_none() {
                let scripts = p.plan.as_ref().map_or(0, |pl| pl.scripts.len());
                frame.ensure_script_slots(scripts);
                view.frame = Some(frame);
            }
        }
        for n in 0..self.parts.len() {
            let Some(Some(p)) = self.parts.get_mut(n) else {
                continue;
            };
            let telemetry_needed = p.script.telemetry_needed
                || epoch_advanced(
                    &self.channels.telemetry_epochs,
                    n,
                    p.script.telemetry_epoch_seen,
                );
            let ui_needed = show_ui
                && (p.script.look_needed
                    || epoch_advanced(&self.channels.ui_epochs, n, p.script.ui_epoch_seen));
            if !telemetry_needed && !ui_needed {
                continue;
            }
            let viewless = p.view.as_ref().is_none_or(crate::view::View::is_direct);
            let Some(mut frame) = (if viewless {
                p.script.faults_frame.take()
            } else {
                p.view
                    .as_mut()
                    .and_then(|v| v.frame.take())
                    .or_else(|| p.script.faults_frame.take())
            }) else {
                continue;
            };
            if ui_needed {
                p.script.look_needed = false;
            }
            p.script.telemetry_needed = false;
            frame.telemetry_only = viewless || !ui_needed;
            (frame.part, frame.generation) = (n, p.script.generation);
            self.looks_sent += 1;
            self.send(Command::Look(frame));
        }
        self.drain_captures();
        for n in 0..self.parts.len() {
            let Some(Some(p)) = self.parts.get_mut(n) else {
                continue;
            };
            let s = &mut p.script;
            let needed = s.capture_needed
                || epoch_advanced(&self.channels.persist_epochs, n, s.persist_epoch_seen);
            // A script that keeps no values of its own still changes its
            // groups (their levels, purges and round robins), saved with it.
            if !needed || s.asked || s.vars.is_empty() {
                continue;
            }
            s.capture_needed = false;
            s.asked = true;
            let spare = s.spare.take().filter(|c| c.generation == s.generation);
            let mut c = spare.unwrap_or_else(|| {
                let groups = p.plan.as_ref().map_or(0, |plan| plan.groups.len());
                Capture::new(n, s.generation, &s.vars).for_groups(groups)
            });
            c.after(s.latest.as_deref());
            self.captures_sent += 1;
            self.send(Command::Capture(c));
        }
        self.coalesce_pending();
        while let Some(c) = self.pending.pop_front() {
            if let Err(c) = self.channels.commands.send(c) {
                self.pending.push_front(c);
                break;
            }
        }
        self.flush_lua_replies();
    }

    /// Whether any loaded part has an uncaptured script state change or an
    /// in-flight [`Capture`] command waiting on the audio thread.
    pub fn has_captures_in_flight(&self) -> bool {
        self.parts.iter().enumerate().any(|(n, slot)| {
            let Some(p) = slot.as_ref() else {
                return false;
            };
            let s = &p.script;
            let has_vars = s
                .vars
                .iter()
                .any(|v| !v.vars.is_empty() || !v.widgets.is_empty() || v.state);
            has_vars
                && (s.asked
                    || s.capture_needed
                    || epoch_advanced(&self.channels.persist_epochs, n, s.persist_epoch_seen))
        })
    }

    /// Lightweight sum of landed persistent-capture epochs across all loaded parts.
    #[must_use]
    pub fn persist_fingerprint(&self) -> u64 {
        self.parts
            .iter()
            .flatten()
            .fold(0u64, |acc, p| acc.wrapping_add(p.script.persist_epoch_seen))
    }

    /// Drains any script persistence captures already returned by the audio
    /// thread so [`Self::save`] always reads the latest captured script state.
    pub fn drain_captures(&mut self) {
        while let Some(mut c) = self.channels.captured.recv() {
            if let Some(Some(p)) = self.parts.get_mut(c.part)
                && p.script.generation == c.generation
            {
                p.script.persist_epoch_seen = p.script.persist_epoch_seen.max(c.persist_epoch);
                let failed = picks::write_script_files(
                    self.saves.as_deref(),
                    p.source.as_deref(),
                    c.take_files(),
                );
                p.diagnostics
                    .extend(failed.into_iter().map(|detail| ir::Diagnostic {
                        impact: ir::Impact::Cosmetic,
                        feature: "preset".into(),
                        detail,
                    }));
                p.script.asked = false;
                crate::persist::landed(c, &mut p.script.latest, &mut p.script.spare);
            }
        }
    }
}

/// Keeps `Part.sounds` and `PartEditorState::sound_edits` in sync when a
/// direct-bound face knob (`Binding::Param`) writes an amplitude envelope stage.
fn sync_param_to_sounds(
    sounds: &mut crate::sound::Sounds,
    editor_state: &mut crate::edit::PartEditorState,
    scope: ir::Scope,
    addr: ir::ParamAddr,
    value: f32,
) {
    let ir::ParamAddr::EnvelopeStage {
        envelope: None,
        stage,
    } = addr
    else {
        return;
    };
    let param = match stage {
        ir::EnvStage::Attack => crate::sound::Param::Attack,
        ir::EnvStage::Hold => crate::sound::Param::Hold,
        ir::EnvStage::Decay => crate::sound::Param::Decay,
        ir::EnvStage::Sustain => crate::sound::Param::Sustain,
        ir::EnvStage::Release => crate::sound::Param::Release,
        _ => return,
    };
    let val = f64::from(value);
    match scope {
        ir::Scope::Group(g) => {
            let gi = usize::from(g);
            if sounds.set(gi, param, val).is_some() {
                editor_state.record_sound_edit(Some(gi), param, val);
            }
        }
        ir::Scope::Instrument => {
            let mut any = false;
            for g in 0..sounds.len() {
                any |= sounds.set(g, param, val).is_some();
            }
            if any {
                editor_state.record_sound_edit(None, param, val);
            }
        }
        _ => {}
    }
}

mod extra;
use extra::*;

#[cfg(test)]
mod tests {
    use crate::persist::{Var, Vars};

    #[test]
    fn only_a_control_a_snapshot_saves_marks_the_preset_changed() {
        let var = |control, instrument| Var {
            name: "$x".into(),
            real: false,
            text: false,
            base: 0,
            len: 1,
            control: Some(control),
            instrument,
        };
        let vars = [Vars {
            vars: vec![var(1, false), var(2, true)],
            ..Vars::default()
        }];
        assert!(super::saves(&vars, 0, 1));
        assert!(!super::saves(&vars, 0, 2), "a page tab");
        assert!(!super::saves(&vars, 0, 3), "not persistent");
        assert!(!super::saves(&vars, 1, 1), "no such script");
    }

    fn rack() -> super::Rack {
        let store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        super::Rack::new(48_000, store, 64).0
    }

    #[cfg(feature = "compat")]
    #[test]
    fn suspended_audio_coalesces_duplicate_pending_controls_and_bounds_queue() {
        let store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = super::Rack::new(48_000, store, 64);
        let mut inst = super::ir::Instrument {
            name: "CoalesceTest".into(),
            ..super::ir::Instrument::DEFAULT
        };
        inst.scripts.push(super::ir::Script {
            name: "main".into(),
            slot: 0,
            dialect: super::ir::Dialect::Ksp,
            source: r#"on init
                make_perfview
                declare ui_knob $cutoff (0, 1000, 1)
                declare ui_knob $reso (0, 1000, 1)
                declare ui_label $hits (1, 1)
                declare $count
                set_text($hits, "0")
            end on
            on ui_control ($cutoff)
                inc($count)
                set_text($hits, $count)
            end on"#
                .into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        });
        rack.load_ir(0, inst, None).unwrap();
        for _ in 0..2 {
            rack.tick();
            audio.process(64, &[]);
        }
        rack.tick();

        let (cutoff_idx, reso_idx, hits_idx) = {
            let widgets = &rack.parts()[0]
                .as_ref()
                .unwrap()
                .view
                .as_ref()
                .unwrap()
                .tree()
                .widgets;
            (
                widgets.iter().position(|w| w.name == "$cutoff").unwrap(),
                widgets.iter().position(|w| w.name == "$reso").unwrap(),
                widgets.iter().position(|w| w.name == "$hits").unwrap(),
            )
        };

        // Suspend audio (`audio.process` NOT called) and flood 2,000 drag steps:
        // first 256 fill the lock-free SPSC ring, remaining 1,744 spill into `pending`
        // and must coalesce down to <= 2 entries (latest `$cutoff` and latest `$reso`)!
        for step in 1..=2_000u64 {
            rack.control_with_seq(
                0,
                cutoff_idx,
                None,
                (step % 900 + 1) as f64,
                Default::default(),
                step * 2 - 1,
            );
            rack.control_with_seq(
                0,
                reso_idx,
                None,
                (step % 500 + 1) as f64,
                Default::default(),
                step * 2,
            );
        }
        assert!(
            rack.pending_commands() <= 2,
            "duplicate suspended drag steps must coalesce in pending (got {})",
            rack.pending_commands()
        );

        // Also flood 2,500 distinct transient Play events while suspended: pending stays <= MAX_PENDING_COMMANDS.
        for k in 0..2_500u32 {
            rack.play(kontra_engine::Event::midi1(
                0xB0,
                (k % 120) as u8,
                (k % 127) as u8,
            ));
        }
        assert!(
            rack.pending_commands() <= super::MAX_PENDING_COMMANDS,
            "pending queue exceeded MAX_PENDING_COMMANDS: {}",
            rack.pending_commands()
        );

        // Re-assert final target values and resume `audio.process`: the final knob values
        // and highest `applied_seq` land cleanly without replaying thousands of stale steps.
        rack.control_with_seq(0, cutoff_idx, None, 777.0, Default::default(), 9_001);
        rack.control_with_seq(0, reso_idx, None, 333.0, Default::default(), 9_002);
        for _ in 0..8 {
            audio.process(64, &[]);
            rack.tick();
        }
        audio.process(64, &[]);
        rack.tick();

        assert_eq!(rack.pending_commands(), 0);
        let view = rack.parts()[0].as_ref().unwrap().view.as_ref().unwrap();
        assert_eq!(view.applied_seq, 9_002);
        assert_eq!(view.tree().widgets[cutoff_idx].number(), 777.0);
        assert_eq!(view.tree().widgets[reso_idx].number(), 333.0);
        let executed_callbacks: usize = view.tree().widgets[hits_idx].text.parse().unwrap();
        assert!(
            executed_callbacks <= 260,
            "expected coalesced pending callbacks (ring + 1 coalesced), got {executed_callbacks}"
        );
    }

    #[test]
    fn a_multi_past_the_rack_is_refused_before_it_changes_anything() {
        let mut rack = rack();
        let err = rack
            .load(super::MAX_PARTS, std::path::Path::new("missing.nkm"))
            .unwrap_err();
        assert!(
            matches!(err, crate::Error::PartOutOfRange { .. }),
            "got {err}"
        );
        assert!(rack.multi().is_none());
    }

    /// `set_multi` could not read the multi but kept its path; the load that
    /// later reads it still installs its scripts.
    #[cfg(feature = "compat")]
    #[test]
    fn a_multi_read_afresh_installs_its_scripts_at_the_path_already_held() {
        let mut rack = rack();
        let path = std::path::Path::new("later.nkm");
        rack.set_multi(Some(path));
        assert_eq!(rack.multi(), Some(path));
        rack.take_notices();
        let script = super::ir::Script {
            name: "m".into(),
            slot: 0,
            dialect: super::ir::Dialect::Ksp,
            source: "on init\n this is not ksp\nend on".into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        };
        rack.install_multi_scripts(Some(path), vec![script]);
        let notices = rack.take_notices();
        assert!(
            notices.iter().any(|n| n.starts_with("multi script:")),
            "the scripts were built: {notices:?}"
        );
    }

    /// Loading a base `.nki` itself drops every part's decoded copy of it.
    #[cfg(feature = "compat")]
    #[test]
    fn reloading_a_base_nki_drops_the_snapshot_bases_decoded_from_it() {
        let nki = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/kontakt-envelope/case0.nki");
        let base = kontra_format_kontakt::open_snapshot_base(&nki).unwrap();
        let mut rack = rack();
        rack.snapshot_bases[1] = Some(std::sync::Arc::new(base));
        assert!(rack.snapshot_base_for(1, &nki).is_some());
        rack.load(0, &nki).unwrap();
        assert!(rack.snapshot_base_for(1, &nki).is_none());
        assert!(rack.snapshot_base_for(0, &nki).is_none());
    }

    #[cfg(feature = "compat")]
    #[test]
    fn encode_midi_port_table_handles_port_local_and_flat_64_maps() {
        // Kontakt < 0x77: each of the 4 ports carries local 0..16 indices.
        let local_identity: [Vec<u32>; 4] = std::array::from_fn(|_| (0..16).collect());
        let encoded = super::encode_midi_port_table(&local_identity);
        let expected: [u8; 64] = std::array::from_fn(|i| i as u8);
        assert_eq!(encoded, expected);

        // Port-local remap inside Port B (swapping ch 0 <-> ch 1) stays inside Port B (16..32).
        let mut local_remap: [Vec<u32>; 4] = std::array::from_fn(|_| (0..16).collect());
        local_remap[1][0] = 1;
        local_remap[1][1] = 0;
        let encoded_remap = super::encode_midi_port_table(&local_remap);
        assert_eq!(encoded_remap[16], 17);
        assert_eq!(encoded_remap[17], 16);
        assert_eq!(encoded_remap[48], 48);

        // Kontakt >= 0x77: flat 0..64 cross-port routing preserved verbatim.
        let mut flat: [Vec<u32>; 4] =
            std::array::from_fn(|p| (0..16).map(|c| (p * 16 + c) as u32).collect());
        flat[1][0] = 48; // Port B ch 1 -> Port D ch 1
        flat[3][15] = 2; // Port D ch 16 -> Port A ch 3
        let encoded_flat = super::encode_midi_port_table(&flat);
        assert_eq!(encoded_flat[16], 48);
        assert_eq!(encoded_flat[63], 2);
        assert_eq!(encoded_flat[0], 0);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn coalescer_preserves_momentary_taps_causal_barriers_and_midi_note_offs() {
        let store = super::Store::new(super::StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = super::Rack::new(48_000, store, 64);
        rack.show_interfaces(crate::view::Interfaces::Shown);

        let mut inst = super::ir::Instrument {
            name: "CoalesceSafety".into(),
            ..super::ir::Instrument::DEFAULT
        };
        inst.scripts.push(super::ir::Script {
            name: "main".into(),
            slot: 0,
            dialect: super::ir::Dialect::Ksp,
            source: r#"on init
                make_perfview
                declare ui_button $trig
                declare ui_switch $page
                declare ui_knob $gain (0, 100, 1)
                declare ui_label $taps (1, 1)
                declare ui_label $p1_gain (1, 1)
                declare ui_label $p2_gain (1, 1)
                declare $tap_edges := 0
                set_text($taps, "0")
                set_text($p1_gain, "0")
                set_text($p2_gain, "0")
            end on
            on ui_control ($trig)
                if ($trig = 1)
                    inc($tap_edges)
                    set_text($taps, $tap_edges)
                end if
            end on
            on ui_control ($gain)
                if ($page = 0)
                    set_text($p1_gain, $gain)
                else
                    set_text($p2_gain, $gain)
                end if
            end on"#
                .into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        });
        rack.load_ir(0, inst, None).unwrap();
        for _ in 0..2 {
            rack.tick();
            audio.process(64, &[]);
        }
        rack.tick();

        let (trig_idx, page_idx, gain_idx, taps_idx, p1_idx, p2_idx) = {
            let widgets = &rack.parts()[0]
                .as_ref()
                .unwrap()
                .view
                .as_ref()
                .unwrap()
                .tree()
                .widgets;
            (
                widgets.iter().position(|w| w.name == "$trig").unwrap(),
                widgets.iter().position(|w| w.name == "$page").unwrap(),
                widgets.iter().position(|w| w.name == "$gain").unwrap(),
                widgets.iter().position(|w| w.name == "$taps").unwrap(),
                widgets.iter().position(|w| w.name == "$p1_gain").unwrap(),
                widgets.iter().position(|w| w.name == "$p2_gain").unwrap(),
            )
        };

        // Fill the 256-slot SPSC ring while audio is suspended so all subsequent commands enter `pending`.
        for k in 0..260u16 {
            rack.play(kontra_engine::Event::midi1(0xB0, 1, (k & 0x7F) as u8));
        }
        assert!(rack.pending_commands() > 0);

        // 1. Momentary press (1.0) + release (0.0) twice in `pending`: neither 1.0 edge may be coalesced away!
        rack.control_with_seq(0, trig_idx, None, 1.0, Default::default(), 10);
        rack.control_with_seq(0, trig_idx, None, 0.0, Default::default(), 11);
        rack.control_with_seq(0, trig_idx, None, 1.0, Default::default(), 12);
        rack.control_with_seq(0, trig_idx, None, 0.0, Default::default(), 13);

        // 2. Causal barrier: Page 0 ($page=0) -> $gain=20..80 -> Page 1 ($page=1) -> $gain=30..55.
        rack.control_with_seq(0, page_idx, None, 0.0, Default::default(), 20);
        for v in [20.0, 45.0, 80.0] {
            rack.control_with_seq(0, gain_idx, None, v, Default::default(), 21);
        }
        rack.control_with_seq(0, page_idx, None, 1.0, Default::default(), 22);
        for v in [30.0, 55.0] {
            rack.control_with_seq(0, gain_idx, None, v, Default::default(), 23);
        }

        for _ in 0..8 {
            audio.process(64, &[]);
            rack.tick();
        }
        audio.process(64, &[]);
        rack.tick();

        let widgets = &rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree()
            .widgets;
        assert_eq!(
            widgets[taps_idx].text, "2",
            "both momentary 1.0 presses must execute without being coalesced by trailing 0.0 releases"
        );
        assert_eq!(
            widgets[p1_idx].text, "80",
            "Page-0 continuous knob drag must execute before Page-1 switch barrier"
        );
        assert_eq!(
            widgets[p2_idx].text, "55",
            "Page-1 continuous knob drag must not coalesce backward across Page-1 switch barrier"
        );

        // 3. NoteOff non-eviction under MAX_PENDING_COMMANDS overflow (host NoteOff, MIDI 1 0x80, MIDI 1 0x90 vel 0, MIDI 2 0x80).
        let mut q = std::collections::VecDeque::new();
        let host_off = kontra_engine::Event::NoteOff(kontra_engine::HostPattern {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: false,
        });
        let midi1_80 = kontra_engine::Event::midi1(0x80, 61, 64);
        let midi1_90_v0 = kontra_engine::Event::midi1(0x90, 62, 0);
        let midi2_80 = kontra_engine::Event::Ump([0x4080_3F00, 0]);
        for ev in [host_off, midi1_80, midi1_90_v0, midi2_80] {
            super::push_pending_coalesced(&mut q, super::Command::Play(ev));
        }
        for i in 0..(super::MAX_PENDING_COMMANDS + 256) {
            super::push_pending_coalesced(
                &mut q,
                super::Command::Play(kontra_engine::Event::midi1(
                    0xB0,
                    (i % 120) as u8,
                    (i % 127) as u8,
                )),
            );
        }
        assert_eq!(q.len(), super::MAX_PENDING_COMMANDS);
        let kept_offs = q
            .iter()
            .filter(|cmd| matches!(cmd, super::Command::Play(ev) if super::is_note_off_event(ev)))
            .count();
        assert_eq!(
            kept_offs, 4,
            "pending queue overflow must never evict host or MIDI 1.0/2.0 NoteOff commands"
        );
    }

    #[test]
    fn background_loader_offloads_restore_and_preset_and_multi() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let dir = std::env::temp_dir().join(format!(
            "kontra_bg_loader_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sfz = dir.join("tone.sfz");
        std::fs::write(&sfz, "<region> sample=*sine key=60\n").unwrap();

        let (tx, rx) = mpsc::channel();
        let mut rack = rack();
        rack.load_in_background(move || {
            let _ = tx.send(());
        });

        // 1. `state::restore` posts to `kontra-loader` and marks `has_pending_restore()`.
        let saved = crate::state::Saved::new(vec![crate::state::SavedPart::new(
            0,
            sfz.clone(),
            super::Mix::DEFAULT,
        )]);
        assert!(rack.restore(&saved).is_empty());
        assert!(rack.has_pending_restore(), "restore must run off rack lock");
        assert!(rack.in_flight() > 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && (rack.has_pending_restore() || rack.in_flight() > 0) {
            let _ = rx.recv_timeout(Duration::from_millis(50));
            let _ = rack.finish_loads();
        }
        assert!(!rack.has_pending_restore());
        assert_eq!(rack.in_flight(), 0);
        assert!(rack.parts()[0].is_some(), "restored part installed");

        // 2. User preset load also dispatches through `kontra-loader` off the rack lock.
        let preset_path = rack
            .save_preset(
                0,
                &dir,
                "TestLib",
                "WarmTone",
                crate::presets::Overwrite::Create,
            )
            .expect("save user preset");
        rack.remove(0);
        assert!(rack.load(0, &preset_path).is_ok());
        assert!(rack.in_flight() > 0, "user preset must load off rack lock");
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && rack.in_flight() > 0 {
            let _ = rx.recv_timeout(Duration::from_millis(50));
            let _ = rack.finish_loads();
        }
        assert!(rack.parts()[0].is_some(), "user preset installed");

        // 3. `set_multi` also dispatches off the rack lock instead of reading synchronously.
        #[cfg(feature = "compat")]
        {
            let missing_multi = dir.join("missing.nkm");
            rack.set_multi(Some(&missing_multi));
            assert!(
                rack.in_flight() > 0,
                "set_multi must resolve/parse on background loader thread"
            );
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline && rack.in_flight() > 0 {
                let _ = rx.recv_timeout(Duration::from_millis(50));
                let _ = rack.finish_loads();
            }
            assert_eq!(rack.in_flight(), 0);
            assert!(
                rack.take_notices()
                    .iter()
                    .any(|n| n.starts_with("multi script:")),
                "multi_scripts error notice delivered after background job landed"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn ample_state_extensions_are_recognized_for_direct_face_dispatch() {
        use std::path::Path;
        for name in [
            "Default.agmstate",
            "Clean.agvcstate",
            "Metal.amhstate",
            "Custom.aspreset",
            "Factory.amp",
            "Studio.acpf",
        ] {
            assert!(
                super::is_ample_source(Path::new(name)),
                "expected Ample face dispatch for {name}"
            );
        }
        assert!(!super::is_ample_source(Path::new("Kit.sd3p")));
        assert!(!super::is_ample_source(Path::new("Piano.sfz")));
    }

    #[test]
    fn failed_async_load_does_not_record_completed_recent_while_success_does() {
        use super::Rack;
        use kontra_stream::{Store, StoreConfig};
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let dir = std::env::temp_dir().join(format!("kontra-recent-async-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let good_sfz = dir.join("good.sfz");
        let bad_path = dir.join("missing.sfz");
        std::fs::write(&good_sfz, "<region> sample=*sine key=60\n").unwrap();

        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(48_000, store, 512);
        let (tx, rx) = mpsc::channel();
        rack.load_in_background(move || {
            let _ = tx.send(());
        });

        // 1. Failing load must NOT emit into `take_completed_recent`.
        rack.load(0, &bad_path).unwrap();
        rack.track_recent_load(0, bad_path.clone());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && rack.in_flight() > 0 {
            let _ = rx.recv_timeout(Duration::from_millis(25));
            let _ = rack.finish_loads();
        }
        assert!(rack.parts()[0].is_none());
        assert!(
            rack.take_completed_recent().is_empty(),
            "failed async load must never record recent"
        );

        // 2. Succeeding load MUST emit into `take_completed_recent`.
        rack.load(0, &good_sfz).unwrap();
        rack.track_recent_load(0, good_sfz.clone());
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && rack.in_flight() > 0 {
            let _ = rx.recv_timeout(Duration::from_millis(25));
            let _ = rack.finish_loads();
        }
        assert!(rack.parts()[0].is_some());
        assert_eq!(rack.take_completed_recent(), vec![good_sfz]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn drum_kit_instrument_auto_dispatches_to_drum_kit_face() {
        use super::Rack;
        use kontra_engine::ir;
        use kontra_stream::{Store, StoreConfig};
        use std::path::PathBuf;

        let mut kit = ir::Instrument::DEFAULT;
        kit.name = "Hydrogen Mini Kit".into();
        kit.source_path = Some(PathBuf::from("/kits/mini/drumkit.xml"));
        let make_zone = |id: u32, key: u8| ir::Zone {
            id,
            sample: 0,
            keys: key..=key,
            velocities: 1..=127,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root: key,
            tune: 0.0,
            volume_db: 0.0,
            pan: 0.0,
            start: 0,
            end: 0,
            start_mod: 0,
            loops: Vec::new(),
            one_shot: true,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        };
        kit.groups = vec![
            ir::Group {
                name: "Kick".into(),
                one_shot: true,
                keytrack: 0.0,
                zones: vec![make_zone(0, 36)],
                ..ir::Group::DEFAULT
            },
            ir::Group {
                name: "Snare".into(),
                one_shot: true,
                keytrack: 0.0,
                zones: vec![make_zone(1, 38)],
                ..ir::Group::DEFAULT
            },
        ];
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(48_000, store, 512);
        rack.load_ir(0, kit, Some(PathBuf::from("/kits/mini/drumkit.xml")))
            .unwrap();
        let view = rack.parts()[0]
            .as_ref()
            .and_then(|p| p.view.as_ref())
            .expect("drum kit direct face attached");
        assert!(view.tree().performance);
        assert!(
            view.tree().widgets.iter().any(|w| w.text.contains("Kick")),
            "expected drum pad widgets in face"
        );
    }

    /// UI-06: `ui_xy` button-down (`mouse = 1`) followed by drag (`mouse = 3`) and
    /// button-up (`mouse = 2`) must all be preserved in chronological order, while
    /// repeated drag updates on the same cell coalesce cleanly and cursor switches
    /// across cells (`cell = 0` vs `cell = 2`) are never merged.
    #[test]
    fn xy_press_drag_release_and_cursor_switches_are_preserved_in_order() {
        use std::collections::VecDeque;

        use kontra_ui_model::UiModifiers;

        use super::{Command, push_pending_coalesced};

        let mut q = VecDeque::new();
        let make_xy_cmd =
            |cell: u32, value: i64, mouse: u8, continuous: bool, ui_seq: u64| Command::Control {
                part: 0,
                generation: 1,
                ui_seq,
                slot: 0,
                id: 1001,
                cell,
                value,
                keys: UiModifiers::default(),
                continuous,
                mouse,
            };

        // Even if a caller passes `continuous: true` on `mouse = 1` or `2`,
        // `push_pending_coalesced` must NEVER coalesce press/release away.
        push_pending_coalesced(&mut q, make_xy_cmd(0, 100, 1, true, 1));
        push_pending_coalesced(&mut q, make_xy_cmd(0, 200, 3, true, 2));
        push_pending_coalesced(&mut q, make_xy_cmd(0, 350, 3, true, 3));
        push_pending_coalesced(&mut q, make_xy_cmd(0, 350, 2, true, 4));
        // Cursor switch to cursor 1 (`cell = 2`) must stay distinct from cursor 0 (`cell = 0`).
        push_pending_coalesced(&mut q, make_xy_cmd(2, 500, 1, false, 5));
        push_pending_coalesced(&mut q, make_xy_cmd(2, 600, 3, true, 6));
        push_pending_coalesced(&mut q, make_xy_cmd(2, 600, 2, false, 7));

        let observed: Vec<(u32, i64, u8)> = q
            .iter()
            .map(|cmd| match *cmd {
                Command::Control {
                    cell, value, mouse, ..
                } => (cell, value, mouse),
                _ => panic!("expected Command::Control"),
            })
            .collect();
        assert_eq!(
            observed,
            vec![
                (0, 100, 1),
                (0, 350, 3),
                (0, 350, 2),
                (2, 500, 1),
                (2, 600, 3),
                (2, 600, 2),
            ],
            "press (1), coalesced latest drag (3), and release (2) must be preserved in order per cursor"
        );
    }

    /// UI-06 end-to-end through `Rack::control_mouse_with_seq` on a real `Kind::Xy`
    /// widget: press (1), multiple drags (3), and release (2) reach the queue in order.
    #[cfg(feature = "compat")]
    #[test]
    fn rack_control_mouse_on_xy_preserves_down_drag_up_order() {
        use kontra_engine::ir;
        use kontra_stream::{Store, StoreConfig};
        use kontra_ui_model::UiModifiers;

        use super::{Command, Rack};

        let ksp = r#"
on init
    make_perfview
    declare ui_xy ?pad[4]
end on
"#;
        let inst = ir::Instrument {
            name: "XyTest".into(),
            scripts: vec![ir::Script {
                name: "XY".into(),
                slot: 0,
                dialect: ir::Dialect::Ksp,
                source: ksp.into(),
                saved: Vec::new(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            }],
            ..ir::Instrument::DEFAULT
        };
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = Rack::new(48_000, store, 512);
        rack.load_ir(0, inst, None).unwrap();
        // Drain initial install command onto the audio thread.
        audio.process(64, &[]);
        rack.tick();

        let xy_widget = rack.parts()[0]
            .as_ref()
            .and_then(|p| p.view.as_ref())
            .and_then(|v| {
                v.tree()
                    .widgets
                    .iter()
                    .position(|w| matches!(w.kind, kontra_ui_model::Kind::Xy { .. }))
            })
            .expect("ui_xy widget built");

        // Saturate the command ring or inspect pending queue directly via `push_pending_coalesced`
        // by filling the ring before sending press -> drag -> drag -> release.
        let keys = UiModifiers::default();
        // Fill pending directly by calling `control_mouse_with_seq` after saturating `channels.commands`
        while rack.channels.commands.send(Command::Tempo(120.0)).is_ok() {}
        rack.control_mouse_with_seq(0, xy_widget, Some(0), 0.25, keys, 1, 1);
        rack.control_mouse_with_seq(0, xy_widget, Some(0), 0.50, keys, 2, 3);
        rack.control_mouse_with_seq(0, xy_widget, Some(0), 0.75, keys, 3, 3);
        rack.control_mouse_with_seq(0, xy_widget, Some(0), 0.75, keys, 4, 2);
        // Switch to cursor 1 (`cell = 2`): press + release.
        rack.control_mouse_with_seq(0, xy_widget, Some(2), 0.10, keys, 5, 1);
        rack.control_mouse_with_seq(0, xy_widget, Some(2), 0.10, keys, 6, 2);

        let events: Vec<(u32, u8, bool)> = rack
            .pending
            .iter()
            .filter_map(|c| match *c {
                Command::Control {
                    cell,
                    mouse,
                    continuous,
                    ..
                } => Some((cell, mouse, continuous)),
                _ => None,
            })
            .collect();
        assert_eq!(
            events,
            vec![
                (0, 1, false),
                (0, 3, true),
                (0, 2, false),
                (2, 1, false),
                (2, 2, false),
            ],
            "mouse down (1) and up (2) on Kind::Xy must be discrete and preserved around drags (3)"
        );
    }
}
