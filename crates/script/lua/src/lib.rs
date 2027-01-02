//! UVIScript (Luau) on the engine: a [`Machine`] whose callbacks call the
//! same [`HostApi`] as KSP (04-SCRIPT.md §4). The UVI API lives in
//! `prelude.lua` on one host function, `__host(action, ...)`, which exists
//! only while a callback runs (an `mlua` scope borrowing the host), so no
//! unsafe code holds the engine.
//!
//! The Luau heap may live in [`alloc`]'s arena: mlua 0.12 allocates through
//! the Rust global allocator, so binaries/cdylibs that want arena routing
//! install [`alloc::Routed`] as their `#[global_allocator]` (or enable the
//! opt-in `routed-allocator` feature). As a library crate, `kontra-lua` never
//! hijacks the embedder's global allocator by default.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use kontra_vm::{Action, CoId, Faults, Foreign, HostApi, HostCall, Machine, Step, Text};
use mlua::thread::ThreadStatus;
use mlua::{Function, Lua, LuaOptions, StdLib, Table, Thread, Value};

pub mod alloc;
mod bridge;
mod interrupt;
mod literal;
pub mod nui;
pub mod probe;
pub mod runtime;
mod save;
mod ui;

pub use runtime::{
    EffectOp, EffectTarget, KeygroupParamKind, MAX_INLINE_SLICES, MidiFlags, OscParamKind,
    RuntimeChannel, RuntimeReply, RuntimeRequest,
};
pub use ui::{Ui, UiRevisions, Widget};

// Never hijack an embedder's global allocator by default: install `Routed`
// only when explicitly opted in via `routed-allocator` or inside this crate's
// own unit tests (unless `system-allocator` is also active).
#[cfg(all(
    any(feature = "routed-allocator", test),
    not(feature = "system-allocator")
))]
#[global_allocator]
static ROUTED: alloc::Routed = alloc::Routed;

/// Zero-sized static error returned when an audio-mode interrupt aborts a
/// runaway script inside a non-yieldable C call (avoids `format!` / `String`).
#[derive(Debug)]
struct AudioScriptTimeout;

impl std::fmt::Display for AudioScriptTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("script ran too long")
    }
}

impl std::error::Error for AudioScriptTimeout {}

const PRELUDE: &str = concat!(
    include_str!("prelude.lua"),
    "\n",
    include_str!("painter.lua"),
    include_str!("surface.lua"),
);
/// The UI widget classes beyond the generic widget (`widgets.lua`).
const WIDGETS: &str = include_str!("widgets.lua");
/// Luau heap per script while it loads; after, three times what the load
/// left, room for the 200% GC goal and a cycle's garbage. UVI has no cap
/// (its Lua pool adds 1 MB regions until the system refuses one).
const MEMORY: usize = 128 << 20;
/// Free arena kept after a load for its callbacks: at least this, or half
/// the heap the load built (spikes/luau-alloc-mlua.md, "Per-script arena rule").
const HEADROOM: usize = 8 << 20;
/// Interrupt checkpoints (calls and loop back-edges) one run may take before
/// it is stopped: a runaway loop must not hold the audio thread.
const CHECKPOINTS: u32 = 10_000_000;
/// How long one editor run may hold the audio thread before it yields to the
/// next block: 0.5 ms, 19% of a 128-frame block at 48 kHz.
const SLICE: std::time::Duration = std::time::Duration::from_micros(500);
/// The least a run gets whatever the block has left: it must get somewhere.
const MIN_SLICE: std::time::Duration = std::time::Duration::from_micros(100);
/// Safepoints between the checks of an editor run's deadline.
const SLICE_STRIDE: u32 = 8;
thread_local! {
    /// When the run in progress must yield (editor runs only).
    static DEADLINE: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
    /// The interrupt asked the run to yield at its deadline.
    static SLICED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Nesting depth of synchronous `run(f)` child resumes on this thread.
    static RUN_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// What a callback the editor started (a widget moved by a user, a route or a
/// restore) and what it spawns may take.
const UI_CHECKPOINTS: u32 = 400_000_000;
/// Loading and restoring widgets runs off the audio thread and can traverse
/// large instrument trees; it is bounded independently of callbacks.
const LOAD_CHECKPOINTS: u32 = 100_000_000;
static DROPPED_PARAMS: AtomicU64 = AtomicU64::new(0);

/// Total unforwarded `Element:setParameter` calls recorded across Lua machines.
#[must_use]
pub fn dropped_params_total() -> u64 {
    DROPPED_PARAMS.load(Ordering::Relaxed)
}

/// Callbacks that may run or wait at once, each on a resident coroutine;
/// spawned tasks take the [`kontra_vm::TASKS`] slots after them.
const COROUTINES: usize = 256;
/// High half of the 20-bit `CallbackId` space (`0x8_0000..=0xF_FFFF`), reserved
/// for Lua `run()` and `spawn()` child coroutines so their IDs never collide
/// with the engine's sequential callback IDs (`1, 2, ...`).
const TASK_CB_BASE: u32 = 0x8_0000;
const TASK_CB_MASK: u32 = 0x7_FFFF;
const NON_EVENT_BIT: u64 = 1 << 31;

const fn next_task_cb_id(next: &mut u32) -> u32 {
    let id = (*next & TASK_CB_MASK) | TASK_CB_BASE;
    *next = (next.wrapping_add(1) & TASK_CB_MASK) | TASK_CB_BASE;
    id
}

const fn replace_callback_id(base_ctx: u64, cb_id: u32) -> u64 {
    let id20 = (cb_id & 0xF_FFFF) as u64;
    let cleared = base_ctx & !(0xF_FFFFu64 << 40);
    let with_high = cleared | (id20 << 40);
    if (base_ctx & NON_EVENT_BIT) != 0 {
        (with_high & !0xFFFF_FFFFu64) | id20 | NON_EVENT_BIT
    } else {
        with_high
    }
}

/// Sentinel widget index passed through `Engine::set_widget` to invoke UVI's
/// `onLoadIntoSlot(slotIndex)` callback with a live [`HostApi`] when a program
/// is installed into a rack slot.
pub const LOAD_INTO_SLOT_WIDGET: u32 = u32::MAX;

/// Which UVI callbacks a script defines, by the engine's entry number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Callbacks {
    pub init: bool,
    pub note: bool,
    pub release: bool,
    pub controller: bool,
    /// `onTransport`: the host started or stopped.
    pub transport: bool,
    /// `onPolyAfterTouch`.
    pub poly_at: bool,
    /// `onProgramChange` / `onEvent` via engine `midi_in` (0xC0).
    pub midi_in: bool,
    /// `onLoadIntoSlot(slotIndex)`.
    pub load_into_slot: bool,
    /// `onNoteDepressed(e)`.
    pub note_depressed: bool,
}

impl Callbacks {
    pub const INIT: u32 = 0;
    pub const NOTE: u32 = 1;
    pub const RELEASE: u32 = 2;
    pub const CONTROLLER: u32 = 3;
    /// The editor moved one of the script's widgets.
    pub const WIDGET: u32 = 4;
    /// The host's transport started or stopped.
    pub const TRANSPORT: u32 = 5;
    /// Polyphonic aftertouch.
    pub const POLY_AT: u32 = 6;
    /// Raw MIDI-in (used for `onProgramChange` 0xC0 dispatch).
    pub const MIDI_IN: u32 = 7;
    /// Host installed the program into a rack slot (`onLoadIntoSlot`).
    pub const LOAD_INTO_SLOT: u32 = 8;
}

/// A script that loaded once: its source, the modules `require` finds, and
/// the callbacks it defines.
#[derive(Debug)]
pub struct Compiled {
    source: String,
    modules: Arc<HashMap<String, String>>,
    saved: Arc<Vec<(String, String)>>,
    pub callbacks: Callbacks,
    /// Its controls' names ([`Foreign::controls`]).
    controls: Vec<String>,
    /// The interface the script built as it loaded.
    pub ui: Ui,
    /// Initial UVI MIDI routing flags read from `__midi_flags` after load.
    midi_flags: MidiFlags,
    /// Optional lock-free runtime swap channel attached by the host.
    runtime: Option<Arc<RuntimeChannel>>,
    /// The state that load built, for the first machine (a big program's
    /// state is tens of MB and a second of load).
    built: Mutex<Option<Built>>,
}

/// A state, its interrupt count and the arena it lives in (dropped last).
type Built = (Lua, Arc<AtomicU32>, alloc::Claim);

/// Loads `source` once, with `modules` (name, source) for `require` and the
/// widgets' `saved` values (`name=value`), to learn its callbacks. Each
/// engine then builds its own state from it.
///
/// # Errors
/// The script's syntax or load-time error, as Luau reports it.
pub fn compile(
    source: &str,
    modules: &[(String, String)],
    saved: &[String],
) -> Result<Compiled, String> {
    let (modules, saved) = inputs(modules, saved);
    let arena = alloc::Claim::arena();
    let load = arena.load();
    let built = state(source, &modules, &saved).map_err(|e| e.to_string());
    drop(load);
    let (lua, checkpoints) = built?;
    let defined = |name: &str| matches!(lua.globals().get::<Value>(name), Ok(Value::Function(_)));
    let has_note = defined("onNote") || defined("onEvent");
    let callbacks = Callbacks {
        // Always: init pushes the levels the program tree sets.
        init: true,
        note: has_note,
        release: has_note
            || defined("onRelease")
            || defined("onEvent")
            || defined("onNoteDepressed")
            || source.contains("waitForRelease")
            || modules.values().any(|m| m.contains("waitForRelease")),
        // Pitch bend, channel pressure, and program change reach scripts as controllers;
        // scripts with note callbacks also track downstream CC64 sustain pedal state.
        controller: has_note
            || [
                "onController",
                "onPitchBend",
                "onAfterTouch",
                "onProgramChange",
                "onEvent",
            ]
            .into_iter()
            .any(defined),
        transport: defined("onTransport"),
        poly_at: defined("onPolyAfterTouch") || defined("onEvent"),
        midi_in: defined("onProgramChange") || defined("onEvent"),
        load_into_slot: defined("onLoadIntoSlot"),
        note_depressed: defined("onNoteDepressed"),
    };
    let controls = lua
        .globals()
        .get::<Table>("__controls")
        .map(|t| {
            t.sequence_values::<Table>()
                .flatten()
                .map(|c| c.get::<String>("name").unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();
    let midi_flags =
        lua.globals()
            .get::<Table>("__midi_flags")
            .ok()
            .map_or_else(MidiFlags::default, |t| MidiFlags {
                data_entry_as_cc: t.raw_get::<bool>("data_entry_as_cc").unwrap_or(false),
                nrpn_as_cc: t.raw_get::<bool>("nrpn_as_cc").unwrap_or(false),
                rpn_as_cc: t.raw_get::<bool>("rpn_as_cc").unwrap_or(false),
            });
    let ui = ui::read(&lua);
    Ok(Compiled {
        source: source.into(),
        modules,
        saved,
        callbacks,
        controls,
        ui,
        midi_flags,
        runtime: None,
        built: Mutex::new(Some((lua, checkpoints, arena))),
    })
}

/// A sample the script puts on an oscillator as the program loads: the
/// engine group of the oscillator's keygroup, its slot there, the path the
/// script names, and the base note it set.
#[derive(Clone, Debug, PartialEq)]
pub struct SampleLoad {
    pub group: u32,
    pub slot: u16,
    pub path: String,
    pub root: Option<u8>,
}

/// The modules by the name `require` finds them, and the saved widget
/// values split at `=`.
type Inputs = (Arc<HashMap<String, String>>, Arc<Vec<(String, String)>>);

fn inputs(modules: &[(String, String)], saved: &[String]) -> Inputs {
    let mut modules: HashMap<String, String> = modules
        .iter()
        .map(|(name, text)| (module_name(name), text.clone()))
        .collect();
    let saved: Vec<(String, String)> = saved
        .iter()
        .filter_map(|s| s.split_once('='))
        .map(|(name, value)| (name.into(), value.into()))
        .collect();
    // A project's saved state (`onSave`, see [`STATE`]) over the program's.
    if let Some((_, state)) = saved.iter().find(|(name, _)| name == STATE) {
        modules.insert(STATE.into(), format!("return {state}"));
    }
    (Arc::new(modules), Arc::new(saved))
}

/// The saved entry, and the module `onLoad` takes, of what `onSave` returned.
pub const STATE: &str = "__state";

/// Data modules named so are files a script reads after load (`loadData`,
/// `loadState`), by bank path; the format reader carries them.
pub const FILE: &str = "__file/";

/// Runs a program's load once, off the audio thread (init, then `onLoad`),
/// and returns the samples it loads; arguments as [`compile`]. A script that
/// fails part way returns what it loaded before.
#[must_use]
pub fn sample_loads(
    source: &str,
    modules: &[(String, String)],
    saved: &[String],
) -> Vec<SampleLoad> {
    let (modules, saved) = inputs(modules, saved);
    let Ok((lua, checkpoints)) = state(source, &modules, &saved) else {
        return Vec::new();
    };
    checkpoints.store(0, Ordering::Relaxed);
    let Ok(loads) = lua
        .globals()
        .get::<Function>("__record")
        .and_then(|record| record.call::<Table>(()))
    else {
        return Vec::new();
    };
    loads
        .sequence_values::<Table>()
        .filter_map(|load| {
            let load = load.ok()?;
            let int = |i: usize| number(&load.get::<Value>(i).ok()?);
            Some(SampleLoad {
                group: u32::try_from(int(1)? as i64).ok()?,
                slot: u16::try_from(int(2)? as i64).ok()?,
                path: load.get::<String>(3).ok()?,
                root: int(4).and_then(|n| u8::try_from(n as i64).ok()),
            })
        })
        .collect()
}

impl Foreign for Compiled {
    fn controls(&self) -> &[String] {
        &self.controls
    }

    fn machine(&self) -> Box<dyn Machine> {
        Box::new(self.lua_machine())
    }
}

impl Compiled {
    /// Attaches (or returns the existing) lock-free [`RuntimeChannel`] so the
    /// host control thread can service `loadSample`, `loadMapping`,
    /// `setPlaybackOptions`, dynamic effect mutations, and live parameter edits
    /// off the audio thread.
    pub fn enable_runtime(&mut self) -> Arc<RuntimeChannel> {
        let rt = self.runtime.get_or_insert_with(RuntimeChannel::new);
        rt.set_midi_flags(self.midi_flags);
        rt.set_wants_midi_in(self.callbacks.midi_in);
        Arc::clone(rt)
    }

    /// Latest UVI MIDI routing flags (`enable_data_entry_as_cc`,
    /// `enable_nrpn_as_cc`, `enable_rpn_as_cc`).
    #[must_use]
    pub fn midi_flags(&self) -> MidiFlags {
        self.runtime
            .as_ref()
            .map_or(self.midi_flags, |rt| rt.midi_flags())
    }

    /// Builds a concrete [`LuaMachine`] for callers that inspect Lua-specific
    /// dirty revisions ([`LuaMachine::ui_revisions`], [`LuaMachine::widget_revision`]).
    #[must_use]
    pub fn build_lua_machine(&self) -> LuaMachine {
        self.lua_machine()
    }

    fn lua_machine(&self) -> LuaMachine {
        let built = self.built.lock().ok().and_then(|mut b| b.take());
        let (lua, checkpoints, arena) = match built {
            Some(built) => built,
            None => {
                let arena = alloc::Claim::arena();
                let load = arena.load();
                let built = state(&self.source, &self.modules, &self.saved);
                drop(load);
                // `compile` loaded the same source, so this fails only on memory.
                let Ok((lua, checkpoints)) = built else {
                    return LuaMachine::empty(arena);
                };
                (lua, checkpoints, arena)
            }
        };
        let load = arena.load();
        if let Some(rt) = &self.runtime {
            let _ = register_runtime(&lua, rt);
        }
        // Each slot's coroutine, made here so no start makes one.
        let idle = lua.create_function(|_, ()| Ok(())).ok();
        let residents = (0..COROUTINES).map(|_| Slot {
            resident: idle
                .as_ref()
                .and_then(|f| lua.create_thread(f.clone()).ok()),
            ..Slot::default()
        });
        let tasks = (0..kontra_vm::TASKS).map(|_| Slot::default());
        let slots: Vec<Slot> = residents.chain(tasks).collect();
        let entries = Entries::new(&lua);
        // Resident routes reuse their scope, so running a routed control
        // does not allocate a table on every move.
        if let Some(scopes) = &entries.route_scopes {
            for thread in slots.iter().filter_map(|slot| slot.resident.as_ref()) {
                if let Ok(scope) = lua.create_table_with_capacity(2, 1) {
                    let _ = scopes.raw_set(thread, scope);
                }
            }
        }
        // `__host`'s key exists from the start ([`set_run_globals`]); `__begin_run`
        // and `__end_run` are pre-allocated once so `run()` allocates no Rust
        // closures when assigning a child coroutine's `CoId` / `CallbackId`
        // before its initial `coroutine.resume`.
        let mut host = None;
        if let Some(g) = &entries.globals {
            let _ = g.raw_set("__host", false);
            let _ = g.raw_set("__editing", false);
            host = bridge::register_native_fns(&lua, g);
            // One bridge crossing per run. Keep individual host calls for
            // tracing, statistics and hosts with custom group semantics.
            if let Ok(batch) =
                lua.create_function(move |_, (id, allow, first, count): (i32, bool, i32, u8)| {
                    bridge::with(|lent| {
                        let count = count.min(128);
                        if first >= 0 && lent.host.group_run(id, first as u32, count, allow) {
                            return;
                        }
                        for offset in 0..count {
                            let group = i64::from(first) + i64::from(offset);
                            lent.text_out.clear();
                            let _ = lent.host.call(HostCall {
                                action: Action::SetEventParArr,
                                context: lent.context,
                                ints: &[i64::from(id), 10, i64::from(allow), group],
                                texts: &[],
                                cells: &mut [],
                                text_cells: &mut [],
                                text_out: lent.text_out,
                            });
                        }
                    });
                    Ok(())
                })
            {
                let _ = g.raw_set("__group_run", batch);
            }
            let mut target_lists: Vec<Box<[(i64, i64)]>> = Vec::new();
            if let Ok(lists) = g.raw_get::<Table>("__target_lists") {
                for i in 1..=lists.raw_len() {
                    let mut pairs = Vec::new();
                    if let Ok(tbl) = lists.raw_get::<Table>(i) {
                        for j in 2..=tbl.raw_len() {
                            if let Ok(pair) = tbl.raw_get::<Table>(j)
                                && let (Ok(group), Ok(idx)) =
                                    (pair.raw_get::<i64>(1), pair.raw_get::<i64>(2))
                            {
                                pairs.push((group, idx));
                            }
                        }
                    }
                    target_lists.push(pairs.into_boxed_slice());
                }
                let _ = g.raw_set("__target_lists", Value::Nil);
            }
            let target_lists = Arc::new(target_lists);
            let lfo_targets = Arc::clone(&target_lists);
            if let Ok(lfo_batch) = lua.create_function(
                move |_,
                      (tid, w1, w2, w3, w4, w5, w6, kind, speed, clock): (
                    usize,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                )| {
                    let Some(pairs) = tid.checked_sub(1).and_then(|i| lfo_targets.get(i)) else {
                        return Ok(());
                    };
                    bridge::with(|lent| {
                        for &(group, idx) in pairs.iter() {
                            lent.text_out.clear();
                            let _ = lent.host.call(HostCall {
                                action: Action::LfoSet,
                                context: lent.context,
                                ints: &[group, idx, w1, w2, w3, w4, w5, w6, kind, speed, clock],
                                texts: &[],
                                cells: &mut [],
                                text_cells: &mut [],
                                text_out: lent.text_out,
                            });
                        }
                    });
                    Ok(())
                },
            ) {
                let _ = g.raw_set("__lfo_set_batch", lfo_batch);
            }
            let env_targets = target_lists;
            if let Ok(env_batch) = lua.create_function(
                move |_,
                      (
                    tid,
                    is_ahd,
                    delay,
                    attack,
                    hold,
                    decay,
                    sust,
                    release,
                    ac,
                    dc,
                    rc,
                    fall,
                ): (
                    usize,
                    bool,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                    i64,
                )| {
                    let Some(pairs) = tid.checked_sub(1).and_then(|i| env_targets.get(i)) else {
                        return Ok(());
                    };
                    bridge::with(|lent| {
                        for &(group, idx) in pairs.iter() {
                            if idx < 0 {
                                lent.text_out.clear();
                                let _ = lent.host.call(HostCall {
                                    action: Action::AmpEnvelope,
                                    context: lent.context,
                                    ints: &[
                                        group, attack, hold, decay, sust, release, ac, fall, delay,
                                    ],
                                    texts: &[],
                                    cells: &mut [],
                                    text_cells: &mut [],
                                    text_out: lent.text_out,
                                });
                            } else if is_ahd {
                                for (k, ms, lvl, crv) in [
                                    (0, attack, 1_000_000, ac),
                                    (1, hold, 1_000_000, 0),
                                    (2, decay, 0, dc),
                                ] {
                                    lent.text_out.clear();
                                    let _ = lent.host.call(HostCall {
                                        action: Action::EnvelopePoint,
                                        context: lent.context,
                                        ints: &[group, idx, k, ms, lvl, crv],
                                        texts: &[],
                                        cells: &mut [],
                                        text_cells: &mut [],
                                        text_out: lent.text_out,
                                    });
                                }
                            } else {
                                for (k, ms, lvl, crv) in [
                                    (0, delay, 0, 0),
                                    (1, attack, 1_000_000, ac),
                                    (2, hold, 1_000_000, 0),
                                    (3, decay, sust, dc),
                                    (4, release, 0, rc),
                                ] {
                                    lent.text_out.clear();
                                    let _ = lent.host.call(HostCall {
                                        action: Action::EnvelopePoint,
                                        context: lent.context,
                                        ints: &[group, idx, k, ms, lvl, crv],
                                        texts: &[],
                                        cells: &mut [],
                                        text_cells: &mut [],
                                        text_out: lent.text_out,
                                    });
                                }
                            }
                        }
                    });
                    Ok(())
                },
            ) {
                let _ = g.raw_set("__env_set_batch", env_batch);
            }
            let checkpoints_begin = Arc::clone(&checkpoints);
            if let Ok(begin_run) = lua.create_function(move |_, thread: Thread| {
                let out = bridge::with(|lent| {
                    let residents = COROUTINES.min(lent.slots.len());
                    let free = busy_find_free(lent.busy, residents, lent.slots.len());
                    let Some((i, slot)) = free.and_then(|i| Some((i, lent.slots.get_mut(i)?)))
                    else {
                        lent.faults.no_coroutine += 1;
                        return (Value::Boolean(false), Value::Nil, Value::Nil, Value::Nil);
                    };
                    let Ok(index) = u16::try_from(i) else {
                        lent.faults.no_coroutine += 1;
                        return (Value::Boolean(false), Value::Nil, Value::Nil, Value::Nil);
                    };
                    let child_cb = next_task_cb_id(lent.next_cb_id);
                    let child_ctx = replace_callback_id(lent.base_context, child_cb);
                    busy_set(lent.busy, i);
                    slot.generation = slot.generation.wrapping_add(1);
                    slot.waits = 0;
                    slot.waiting = false;
                    slot.cb_id = child_cb;
                    slot.first = First::Nothing;
                    slot.running = Running::Spawned(thread);
                    slot.context = child_ctx;
                    slot.ui = lent.ui;
                    slot.used = u32::from(lent.ui);
                    let prev_cb = lent.active_cb_id;
                    lent.active_cb_id = child_cb;
                    lent.context = child_ctx;
                    RUN_DEPTH.with(|d| d.set(d.get().saturating_add(1)));
                    let cp_before = if lent.ui {
                        checkpoints_begin.load(Ordering::Relaxed)
                    } else {
                        interrupt::audio_used()
                    };
                    (
                        Value::Number(f64::from(index)),
                        Value::Number(f64::from(slot.generation)),
                        Value::Number(f64::from(prev_cb)),
                        Value::Number(f64::from(cp_before)),
                    )
                });
                Ok(out.unwrap_or((Value::Nil, Value::Nil, Value::Nil, Value::Nil)))
            }) {
                let _ = g.raw_set("__begin_run", begin_run);
            }
            let scopes_end = entries.route_scopes.clone();
            let checkpoints_end = Arc::clone(&checkpoints);
            if let Ok(end_run) = lua.create_function(
                move |_,
                      (slot_idx, slot_gen, prev_cb, cp_before, suspended, ok): (
                    u16,
                    u16,
                    u32,
                    u32,
                    bool,
                    bool,
                )| {
                    RUN_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
                    let raw_sliced = SLICED.with(std::cell::Cell::take);
                    let timed_out = interrupt::is_audio_timed_out();
                    let child_sliced = suspended && raw_sliced && !timed_out;
                    let _ = bridge::with(|lent| {
                        lent.active_cb_id = prev_cb;
                        lent.context = if prev_cb == 0 {
                            lent.base_context
                        } else {
                            replace_callback_id(lent.base_context, prev_cb)
                        };
                        let idx = usize::from(slot_idx);
                        if let Some(slot) = lent.slots.get_mut(idx).filter(|s| {
                            s.generation == slot_gen && !matches!(s.running, Running::Idle)
                        }) {
                            if suspended && !timed_out {
                                if child_sliced {
                                    let spent = checkpoints_end
                                        .load(Ordering::Relaxed)
                                        .saturating_sub(cp_before);
                                    slot.waiting = false;
                                    slot.used = slot.used.saturating_add(spent).max(1);
                                } else {
                                    slot.waiting = true;
                                }
                            } else {
                                if !ok
                                    && let (Some(scopes), Running::Spawned(thread)) =
                                        (&scopes_end, &slot.running)
                                {
                                    LuaMachine::clear_route_scope(scopes, thread);
                                }
                                slot.running = Running::Idle;
                                slot.cb_id = 0;
                                slot.waiting = false;
                                busy_clear(lent.busy, idx);
                            }
                        }
                    });
                    Ok(child_sliced)
                },
            ) {
                let _ = g.raw_set("__end_run", end_run);
            }
        }
        let busy = vec![0u64; slots.len().div_ceil(64)];
        let mut machine = LuaMachine {
            reads: ui::Reads::new(&lua),
            lua: Some(lua),
            checkpoints,
            slots,
            busy,
            entries,
            host,
            host_installed: false,
            text_out: Text::EMPTY,
            runtime: self.runtime.clone(),
            midi_flags: self.midi_flags,
            spawned: VecDeque::with_capacity(kontra_vm::TASKS),
            faults: Faults::default(),
            next_cb_id: TASK_CB_BASE,
            runs: 0,
            gc_steps_left: 0,
            init_co: None,
            widget_run: false,
            load_into_slot_run: false,
            block_left: SLICE,
            arena,
        };
        machine.sync_midi_flags();
        drop(load);
        if let Some(lua) = &machine.lua {
            let live = lua.used_memory();
            // Luau collects once the heap doubles what the last cycle left
            // (its 200% goal), so pre-reserve headroom proportional to live
            // memory and cap Luau's limit strictly inside the arena's free
            // bytes so OOM stays deterministic without spilling to System.
            machine.arena.reserve(HEADROOM.max(2 * live));
            let free = machine.arena.free_bytes();
            // Keep Luau's soft memory_limit strictly below half the arena's
            // free bytes (minus 512 KiB) so mlua's catchable MemoryError fires
            // before TLSF padding/fragmentation could return null and trigger
            // mlua 0.12.2's `handle_alloc_error` abort.
            let headroom = (free / 2).saturating_sub(512 << 10);
            let arena_ceiling = live.saturating_add(headroom);
            let limit = MEMORY
                .max(3 * live)
                .min(arena_ceiling.max(live + (256 << 10)));
            let _ = lua.set_memory_limit(limit);
            // Finish any load-time GC cycle before entering audio scopes so
            // the first incremental `gc_step()` in `begin_block` does not
            // allocate an internal mark/gray buffer on the audio thread.
            let _ = lua.gc_collect();
            // Pause automatic GC so bursts in onNote/onController never run
            // unbounded collections; `begin_block` steps GC incrementally.
            lua.gc_stop();
        }
        machine
    }
}

/// Installs zero-allocation lock-free runtime swap bindings on `lua`'s globals.
/// Called once off the audio thread when [`Compiled::lua_machine`] builds a
/// host-connected script VM.
fn register_runtime(lua: &Lua, rt: &Arc<RuntimeChannel>) -> mlua::Result<()> {
    fn value_text(v: &Value) -> Option<Text> {
        let Value::String(s) = v else { return None };
        let bytes = s.as_bytes();
        Some(Text::from_str_cut(std::str::from_utf8(&bytes).ok()?).0)
    }
    fn opt_bool(v: &Value) -> Option<bool> {
        match *v {
            Value::Boolean(b) => Some(b),
            Value::Integer(i) => Some(i != 0),
            Value::Number(n) => Some(n != 0.0),
            _ => None,
        }
    }
    let opt_u64 = |v: Option<f64>| v.map(|x| x.max(0.0) as u64);
    fn push_with_id(rt: &RuntimeChannel, f: impl FnOnce(u32) -> RuntimeRequest) -> u32 {
        let id = rt.alloc_id();
        if rt.push_request(f(id)) { id } else { 0 }
    }
    let g = lua.globals();
    macro_rules! bind_rt {
        ($name:literal, $ty:ty, |$rt:ident, $args:pat_param| $body:expr) => {{
            let $rt = Arc::clone(rt);
            g.set($name, lua.create_function(move |_, $args: $ty| $body)?)?;
        }};
    }
    type LoadSampleArgs = (
        u32,
        u16,
        Value,
        Option<f64>,
        Option<f64>,
        Value,
        Option<f64>,
        Option<f64>,
        Option<f64>,
    );
    type PlaybackArgs = (
        u32,
        u16,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        Option<f64>,
        Value,
    );

    bind_rt!("__runtime_connected", (), |rt, ()| Ok(rt.is_connected()));
    bind_rt!("__runtime_load_sample", LoadSampleArgs, |rt,
                                                       (
        group,
        slot,
        path,
        root,
        sample_start,
        reverse,
        coarse,
        fine,
        gain,
    )| {
        let Some(path) = value_text(&path) else {
            return Ok(0u32);
        };
        Ok(push_with_id(&rt, |id| RuntimeRequest::LoadSample {
            id,
            group,
            slot,
            path,
            root: root.map(|r| r.round().clamp(0.0, 127.0) as u8),
            sample_start: opt_u64(sample_start),
            reverse: opt_bool(&reverse),
            coarse_tune: coarse.map(|v| v as f32),
            fine_tune: fine.map(|v| v as f32),
            gain: gain.map(|v| v as f32),
        }))
    });
    bind_rt!("__runtime_load_mapping", (u32, u16, Value), |rt,
                                                           (
        group,
        slot,
        path,
    )| {
        let Some(path) = value_text(&path) else {
            return Ok(0u32);
        };
        Ok(push_with_id(&rt, |id| RuntimeRequest::LoadMapping {
            id,
            group,
            slot,
            path,
        }))
    });
    bind_rt!("__runtime_osc_param", (u32, u16, u8, f64), |rt,
                                                          (
        group,
        slot,
        code,
        value,
    )| {
        Ok(OscParamKind::from_code(code).is_some_and(|param| {
            rt.push_request(RuntimeRequest::OscParam {
                group,
                slot,
                param,
                value,
            })
        }))
    });
    bind_rt!("__runtime_kg_param", (u32, u8, f64), |rt,
                                                    (
        group,
        code,
        value,
    )| {
        Ok(KeygroupParamKind::from_code(code).is_some_and(|param| {
            rt.push_request(RuntimeRequest::KeygroupParam {
                group,
                param,
                value,
            })
        }))
    });
    bind_rt!("__runtime_playback_opts", PlaybackArgs, |rt,
                                                       (
        group,
        slot,
        sample_start,
        loop_start,
        loop_end,
        loop_mode,
        reverse,
    )| {
        Ok(push_with_id(&rt, |id| RuntimeRequest::PlaybackOptions {
            id,
            group,
            slot,
            sample_start: opt_u64(sample_start),
            loop_start: opt_u64(loop_start),
            loop_end: opt_u64(loop_end),
            loop_mode: loop_mode.map(|v| v.round().clamp(0.0, 255.0) as u8),
            reverse: opt_bool(&reverse),
        }))
    });
    bind_rt!(
        "__runtime_effect_op",
        (u8, u32, u8, u16, u16, Value),
        |rt, (target_kind, target_idx, op_kind, a, b, effect_type)| {
            let Some(target) = EffectTarget::from_parts(target_kind, target_idx) else {
                return Ok(false);
            };
            let op = match op_kind {
                0 => EffectOp::Insert {
                    index: a,
                    effect_type: value_text(&effect_type).unwrap_or(Text::EMPTY),
                },
                1 => EffectOp::Remove { index: a },
                2 => EffectOp::Move { from: a, to: b },
                _ => return Ok(false),
            };
            Ok(rt.push_request(RuntimeRequest::EffectChain { target, op }))
        }
    );
    bind_rt!(
        "__runtime_effect_param",
        (u8, u32, u16, Value, f64),
        |rt, (target_kind, target_idx, slot, name, value)| {
            let (Some(target), Some(name)) = (
                EffectTarget::from_parts(target_kind, target_idx),
                value_text(&name),
            ) else {
                return Ok(false);
            };
            Ok(rt.push_request(RuntimeRequest::EffectParam {
                target,
                slot,
                name,
                value,
            }))
        }
    );
    bind_rt!("__runtime_poll", Option<Table>, |rt, slices_out| {
        let Some(reply) = rt.pop_reply() else {
            return Ok((None::<u32>, false, 0.0f64, 0u32, 0u16, 0u16));
        };
        if let Some(table) = slices_out {
            let count = usize::from(reply.num_slices).min(MAX_INLINE_SLICES);
            for (i, &start) in reply.slice_starts.iter().take(count).enumerate() {
                let _ = table.raw_set(i + 1, start);
            }
        }
        Ok((
            Some(reply.id),
            reply.ok,
            reply.frames as f64,
            reply.sample_rate,
            reply.num_zones,
            reply.num_slices,
        ))
    });
    bind_rt!("__runtime_sample_rate", (), |rt, ()| {
        Ok(rt.sample_rate())
    });
    bind_rt!("__runtime_cancel_task", u32, |rt, id| {
        Ok(id > 0 && rt.push_request(RuntimeRequest::CancelTask { id }))
    });
    Ok(())
}

/// `require("a.b")` and a member `a/b.lua` name the same module.
fn module_name(name: &str) -> String {
    // A data file a script reads keeps its bank path ([`FILE`]).
    if name.starts_with(FILE) {
        return name.to_lowercase();
    }
    let name = name.trim_end_matches(".lua").replace(['/', '\\'], ".");
    name.rsplit('.').next().unwrap_or(&name).to_lowercase()
}

/// A state with the standard libraries a script may use, its heap capped
/// at [`MEMORY`] and its runs counted: past the limit (at first
/// [`LOAD_CHECKPOINTS`]) a run stops. The count and the limit, to set.
fn sandbox() -> mlua::Result<(Lua, Arc<AtomicU32>, Arc<AtomicU32>)> {
    let libs = StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::COROUTINE | StdLib::BIT;
    let lua = Lua::new_with(libs, LuaOptions::new())?;
    // `prelude.lua` overrides `ipairs` for UVI container tables (`mt.__list`),
    // so mark it mutable to keep Luau's `FORGPREP_INEXT` from bypassing it.
    lua.set_compiler(
        mlua::chunk::Compiler::new()
            .set_optimization_level(2)
            .add_mutable_global("ipairs"),
    );
    lua.set_memory_limit(MEMORY)?;
    // Luau seeds `math.random` from the clock; a fixed seed makes a program
    // play the same on every load, as KSP's `random` does (Behaviour's rng),
    // so renders can be compared.
    lua.load("math.randomseed(0x5EED)").exec()?;
    let checkpoints = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&checkpoints);
    let limit = Arc::new(AtomicU32::new(LOAD_CHECKPOINTS));
    let current_limit = Arc::clone(&limit);
    let audio_timeout = mlua::Error::ExternalError(Arc::new(AudioScriptTimeout));
    lua.set_interrupt(move |lua| {
        if interrupt::is_audio_timed_out() {
            return Err(audio_timeout.clone());
        }
        let used = count.fetch_add(interrupt::stride(), Ordering::Relaxed);
        if used > current_limit.load(Ordering::Relaxed) {
            if alloc::is_audio_mode() {
                return Err(audio_timeout.clone());
            }
            let mut at = format!("script ran too long ({used} checkpoints), at");
            for level in 0..6 {
                let here = lua.inspect_stack(level, |d| {
                    (
                        d.source().short_src.map(|s| s.to_string()),
                        d.current_line(),
                    )
                });
                if let Some((chunk, Some(line))) = here {
                    at.push_str(&format!(" {}:{line}", chunk.unwrap_or_default()));
                }
            }
            return Err(mlua::Error::runtime(at));
        }
        if DEADLINE
            .with(std::cell::Cell::get)
            .is_some_and(|d| std::time::Instant::now() >= d)
        {
            interrupt::set_past(true);
            if interrupt::can_yield() {
                SLICED.with(|s| s.set(true));
                if RUN_DEPTH.with(std::cell::Cell::get) > 0 {
                    // Give `run(f)` in `prelude.lua` enough safepoints after
                    // `coroutine.resume` unwinds to run `__end_run` and push
                    // onto `__spawned` before the parent is checked again.
                    interrupt::set_stride(interrupt::STRIDE);
                    interrupt::set_past(false);
                }
                return Ok(mlua::VmState::Yield);
            }
        }
        Ok(mlua::VmState::Continue)
    });
    interrupt::install(&lua)?;
    Ok((lua, checkpoints, limit))
}

/// A sandboxed state with the prelude, `require` and `source` loaded, and
/// the count its interrupt stops at [`CHECKPOINTS`].
fn state(
    source: &str,
    modules: &Arc<HashMap<String, String>>,
    saved: &[(String, String)],
) -> mlua::Result<(Lua, Arc<AtomicU32>)> {
    let (lua, checkpoints, limit) = sandbox()?;
    let actions = lua.create_table()?;
    for &action in Action::all() {
        actions.set(format!("{action:?}"), action.id())?;
    }
    let globals = lua.globals();
    globals.set("Action", actions)?;
    globals.set("__spawned", lua.create_table()?)?;
    globals.set("__saved", lua.create_table_from(saved.iter().cloned())?)?;
    let strict = std::env::var_os("KONTRA_LUA_STRICT").is_some_and(|v| !v.is_empty() && v != "0");
    globals.set("__lua_strict", strict)?;
    globals.set(
        "__record_dropped_param",
        lua.create_function(|_, ()| {
            DROPPED_PARAMS.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })?,
    )?;
    let (found, files, list_source) = (
        Arc::clone(modules),
        Arc::clone(modules),
        Arc::clone(modules),
    );
    let loaded = lua.create_table()?;
    let runtime_safeenv = Arc::new(AtomicBool::new(true));
    let req_safeenv = Arc::clone(&runtime_safeenv);
    globals.set(
        "require",
        lua.create_function(move |lua, name: String| {
            let key = module_name(&name);
            if let Ok(value) = loaded.get::<Value>(key.as_str())
                && !value.is_nil()
            {
                return Ok(value);
            }
            if name.starts_with("uvi.") && !found.contains_key(&key) {
                return Ok(Value::Boolean(true));
            }
            let text = found
                .get(&key)
                .ok_or_else(|| mlua::Error::runtime(format!("module {name} not found")))?;
            let value = match literal::read(lua, text) {
                Some(value) => value,
                None => load_with_live_globals(
                    lua,
                    text.as_str(),
                    &name,
                    req_safeenv.load(Ordering::Relaxed),
                )?
                .call(())?,
            };
            let value = if value.is_nil() {
                Value::Boolean(true)
            } else {
                value
            };
            loaded.set(key, value.clone())?;
            Ok(value)
        })?,
    )?;
    // A carried data file's value, read fresh each time; nil when absent.
    globals.set(
        "__file",
        lua.create_function(move |lua, path: String| {
            let key = format!("{FILE}{}", path.to_lowercase());
            Ok(files.get(&key).and_then(|text| literal::read(lua, text)))
        })?,
    )?;
    globals.set(
        "__list_files",
        lua.create_function(move |lua, prefix: String| {
            let pref = prefix.trim_matches('/').to_lowercase();
            let mut names: Vec<&str> = list_source
                .keys()
                .filter_map(|k| k.strip_prefix(FILE))
                .filter(|p| {
                    pref.is_empty()
                        || *p == pref
                        || (p.starts_with(pref.as_str())
                            && p.as_bytes().get(pref.len()) == Some(&b'/'))
                })
                .collect();
            names.sort_unstable();
            let out = lua.create_table_with_capacity(names.len(), 0)?;
            for (i, name) in names.into_iter().enumerate() {
                out.raw_set(i + 1, name)?;
            }
            Ok(out)
        })?,
    )?;
    let builtin_snapshot = snapshot_fastcall_builtins(&globals);
    load_with_live_globals(&lua, PRELUDE, "prelude", true)?.call::<()>(())?;
    load_with_live_globals(&lua, WIDGETS, "widgets", true)?.call::<()>(())?;
    let finish_ui = globals.get::<Function>("__restore")?;
    load_with_live_globals(&lua, source, "script", true)?.call::<()>(())?;
    finish_ui.call::<()>(())?;
    // If a script monkey-patched any Luau fastcall builtin (as opposed to
    // adding new helpers like `table.contains`), disable `safeenv` so runtime
    // calls always honor the override instead of taking Luau's fastcall path.
    if !fastcall_builtins_intact(&globals, &builtin_snapshot) {
        runtime_safeenv.store(false, Ordering::Relaxed);
        globals.set_safeenv(false);
    }
    limit.store(UI_CHECKPOINTS, Ordering::Relaxed);
    Ok((lua, checkpoints))
}

/// Compiles and loads a Lua chunk with `safeenv = false` during `luau_load`
/// so mutable thread globals are never frozen into `GETIMPORT` constant slots,
/// then restores `safeenv` to `runtime_safeenv` so execution stays on Luau's
/// native codegen and fastcall paths when all fastcall builtins are intact.
fn load_with_live_globals(
    lua: &Lua,
    source: &str,
    name: &str,
    runtime_safeenv: bool,
) -> mlua::Result<Function> {
    let globals = lua.globals();
    globals.set_safeenv(false);
    let loaded = lua.load(source).set_name(name).into_function();
    globals.set_safeenv(runtime_safeenv);
    loaded
}

/// Luau global / stdlib fastcall builtins that `safeenv = true` accelerates
/// directly (`ipairs` is already marked mutable in `Compiler`; `math.pow` is
/// polyfilled identically to `a ^ b` by `prelude.lua`).
const FASTCALL_GLOBALS: &[&str] = &[
    "assert",
    "getmetatable",
    "next",
    "pairs",
    "pcall",
    "rawequal",
    "rawget",
    "rawlen",
    "rawset",
    "select",
    "setmetatable",
    "tonumber",
    "tostring",
    "type",
    "typeof",
    "unpack",
    "xpcall",
];

const FASTCALL_LIBS: &[(&str, &[&str])] = &[
    (
        "math",
        &[
            "abs", "acos", "asin", "atan", "atan2", "ceil", "clamp", "cos", "cosh", "deg", "exp",
            "floor", "fmod", "frexp", "isfinite", "isinf", "isnan", "ldexp", "lerp", "log",
            "log10", "max", "min", "modf", "rad", "round", "sign", "sin", "sinh", "sqrt", "tan",
            "tanh",
        ],
    ),
    ("string", &["byte", "char", "len", "sub"]),
    ("table", &["insert", "unpack"]),
    (
        "bit32",
        &[
            "arshift", "band", "bnot", "bor", "btest", "bxor", "byteswap", "countlz", "countrz",
            "extract", "lrotate", "lshift", "replace", "rrotate", "rshift",
        ],
    ),
];

fn snapshot_fastcall_builtins(globals: &Table) -> Vec<usize> {
    let mut ptrs = Vec::with_capacity(FASTCALL_GLOBALS.len() + 64);
    for &name in FASTCALL_GLOBALS {
        ptrs.push(
            globals
                .raw_get::<Value>(name)
                .map_or(0, |v| v.to_pointer() as usize),
        );
    }
    for &(lib, members) in FASTCALL_LIBS {
        let tbl = globals.raw_get::<Table>(lib).ok();
        ptrs.push(tbl.as_ref().map_or(0, |t| t.to_pointer() as usize));
        for &m in members {
            ptrs.push(
                tbl.as_ref()
                    .and_then(|t| t.raw_get::<Value>(m).ok())
                    .map_or(0, |v| v.to_pointer() as usize),
            );
        }
    }
    ptrs
}

fn fastcall_builtins_intact(globals: &Table, expected: &[usize]) -> bool {
    snapshot_fastcall_builtins(globals) == expected
}

/// Ends a run's slice mode when it drops, however the run ends.
struct RunMode;

impl Drop for RunMode {
    fn drop(&mut self) {
        DEADLINE.with(|d| d.set(None));
        interrupt::end_audio_budget();
        interrupt::set_past(false);
        interrupt::set_stride(interrupt::STRIDE);
    }
}

#[derive(Default)]
pub(crate) struct Slot {
    /// The slot's own coroutine, built with the machine. A callback start
    /// resets it to the callback (Luau's `lua_resetthread`) instead of
    /// making a thread, so starting one allocates nothing.
    resident: Option<Thread>,
    running: Running,
    /// What the next resume passes: a start's arguments, once.
    first: First,
    generation: u16,
    waits: u32,
    /// Currently parked on a `Step::Wait`, eligible for `stop_wait`.
    waiting: bool,
    /// Distinct 20-bit task `CallbackId` (`0x8_0000..=0xF_FFFF`) for `run()` /
    /// `spawn()` child coroutines (`0` for resident top-level callbacks).
    cb_id: u32,
    context: u64,
    /// Started by the editor, or spawned by a coroutine that was: it has
    /// [`UI_CHECKPOINTS`], not [`CHECKPOINTS`].
    ui: bool,
    /// Checkpoints an editor run spent in the slices before this one, so a
    /// runaway one still ends.
    used: u32,
}

/// What a slot runs.
#[derive(Default)]
enum Running {
    #[default]
    Idle,
    Resident,
    /// A coroutine the script made with `spawn`.
    Spawned(Thread),
}

/// The arguments a callback's first resume passes to its function, in
/// place of a closure bound to them per event.
#[derive(Clone, Copy, Default)]
enum First {
    #[default]
    Nothing,
    Control(i32, f64),
    ControlMod(i32, f64, f64),
}

/// The functions a start resets a resident coroutine to, looked up once.
#[derive(Default)]
struct Entries {
    /// `__entries[0..=LOAD_INTO_SLOT]`, by entry number.
    callbacks: [Option<Function>; Callbacks::LOAD_INTO_SLOT as usize + 1],
    control: Option<Function>,
    control_mod: Option<Function>,
    route_scopes: Option<Table>,
    controls: Option<Table>,
    globals: Option<Table>,
    spawned: Option<Table>,
    sync_external: Option<Function>,
    reset_runtime: Option<Function>,
    midi_flags: Option<Table>,
    key_data_entry: Option<mlua::LuaString>,
    key_nrpn: Option<mlua::LuaString>,
    key_rpn: Option<mlua::LuaString>,
    key_load_into_slot: Option<mlua::LuaString>,
    key_host: Option<mlua::LuaString>,
    key_editing: Option<mlua::LuaString>,
}

impl Entries {
    fn new(lua: &Lua) -> Self {
        let g = lua.globals();
        let table = g.get::<Table>("__entries").ok();
        Self {
            callbacks: std::array::from_fn(|n| table.as_ref()?.get::<Function>(n).ok()),
            control: g.get("__control").ok(),
            control_mod: g.get("__control_mod").ok(),
            route_scopes: g.get("__route_scopes").ok(),
            controls: g.get("__controls").ok(),
            spawned: g.get("__spawned").ok(),
            sync_external: g.get("__sync_external").ok(),
            reset_runtime: g.get("__reset_runtime").ok(),
            midi_flags: g.get("__midi_flags").ok(),
            key_data_entry: lua.create_string("data_entry_as_cc").ok(),
            key_nrpn: lua.create_string("nrpn_as_cc").ok(),
            key_rpn: lua.create_string("rpn_as_cc").ok(),
            key_load_into_slot: lua.create_string("__load_into_slot").ok(),
            key_host: lua.create_string("__host").ok(),
            key_editing: lua.create_string("__editing").ok(),
            globals: Some(g),
        }
    }
}

pub struct LuaMachine {
    /// `None` when the state could not be built: every callback is refused.
    lua: Option<Lua>,
    /// The script's widgets, for the editor's looks.
    reads: Option<ui::Reads>,
    /// The interrupt's count for the current run.
    checkpoints: Arc<AtomicU32>,
    slots: Vec<Slot>,
    /// Bitset of non-idle slots (`slots.len().div_ceil(64)` words) for O(1)
    /// allocation and sparse active-slot iteration in `is_running` / `stop_wait`.
    busy: Vec<u64>,
    entries: Entries,
    /// `__host`, made once as a raw C function.
    host: Option<Function>,
    /// Whether global `__host` currently holds [`Self::host`] (lazily retained
    /// across audio-thread `run()` calls and cleared before `save`/`sync`/`reset`).
    host_installed: bool,
    /// Reusable text scratch for host calls (avoids zeroing 322 bytes per call).
    text_out: Text,
    /// Optional lock-free runtime channel for async swaps and live MIDI flags.
    runtime: Option<Arc<RuntimeChannel>>,
    /// Latest synced UVI MIDI routing flags (`enable_*_as_cc`).
    midi_flags: MidiFlags,
    spawned: VecDeque<(CoId, Option<u64>)>,
    faults: Faults,
    /// Monotonic 20-bit `CallbackId` generator for `run()` / `spawn()` tasks.
    next_cb_id: u32,
    /// Runs of a callback or task, each resume one ([`Machine::runs`]).
    runs: u32,
    /// Remaining incremental GC steps to execute on subsequent blocks after
    /// Lua activity (`0` when idle, avoiding audio-thread arena locks & GC).
    gc_steps_left: u8,
    /// Active `Callbacks::INIT` coroutine, so load-time garbage is collected once it finishes.
    init_co: Option<CoId>,
    /// The next start is a widget the editor moved.
    widget_run: bool,
    /// The next widget start dispatches `onLoadIntoSlot(slotIndex)`.
    load_into_slot_run: bool,
    /// What editor runs may still use of this block: [`SLICE`] for all of them.
    block_left: std::time::Duration,
    /// The state's arena; declared last, so it is given back after the state.
    arena: alloc::Claim,
}

#[inline]
fn busy_set(busy: &mut [u64], i: usize) {
    if let Some(word) = busy.get_mut(i >> 6) {
        *word |= 1u64 << (i & 63);
    }
}

#[inline]
fn busy_clear(busy: &mut [u64], i: usize) {
    if let Some(word) = busy.get_mut(i >> 6) {
        *word &= !(1u64 << (i & 63));
    }
}

#[inline]
fn busy_find_free(busy: &[u64], start: usize, end: usize) -> Option<usize> {
    if start >= end {
        return None;
    }
    let first_word = start >> 6;
    let last_word = (end - 1) >> 6;
    for w in first_word..=last_word {
        let mut mask = !*busy.get(w)?;
        if w == first_word {
            mask &= u64::MAX << (start & 63);
        }
        if w == last_word {
            let valid = (end - 1) & 63;
            mask &= u64::MAX >> (63 - valid);
        }
        if mask != 0 {
            return Some((w << 6) + mask.trailing_zeros() as usize);
        }
    }
    None
}

impl LuaMachine {
    fn empty(arena: alloc::Claim) -> Self {
        Self {
            lua: None,
            reads: None,
            checkpoints: Arc::default(),
            slots: Vec::new(),
            busy: Vec::new(),
            entries: Entries::default(),
            host: None,
            host_installed: false,
            text_out: Text::EMPTY,
            runtime: None,
            midi_flags: MidiFlags::default(),
            spawned: VecDeque::new(),
            faults: Faults::default(),
            next_cb_id: TASK_CB_BASE,
            runs: 0,
            gc_steps_left: 0,
            init_co: None,
            widget_run: false,
            load_into_slot_run: false,
            block_left: SLICE,
            arena,
        }
    }

    /// Resets global `__host = false` before any non-callback Lua entry
    /// (`save_state`, `take_file`, `sync_external`, `reset_state`).
    fn clear_host_global(&mut self) {
        if !self.host_installed {
            return;
        }
        if let (Some(lua), Some(globals)) = (&self.lua, &self.entries.globals) {
            let _ = set_run_globals(
                lua,
                globals,
                self.entries.key_host.as_ref(),
                false,
                self.entries.key_editing.as_ref(),
                false,
                false,
            );
        }
        self.host_installed = false;
    }

    /// Latest UVI MIDI controller routing flags synced from Lua's `__midi_flags`.
    #[must_use]
    pub const fn midi_flags(&self) -> MidiFlags {
        self.midi_flags
    }

    /// Stages `onLoadIntoSlot(slot_index + 1)` for the next `Callbacks::WIDGET` start.
    pub fn stage_load_into_slot(&mut self, slot_index: usize) {
        self.stage_widget(LOAD_INTO_SLOT_WIDGET, (slot_index + 1) as f64, None);
    }

    /// Reads Lua's `__midi_flags` table using pre-interned keys (zero allocations)
    /// and publishes changes into the attached [`RuntimeChannel`].
    fn sync_midi_flags(&mut self) {
        let (Some(tbl), Some(k_de), Some(k_nrpn), Some(k_rpn)) = (
            &self.entries.midi_flags,
            &self.entries.key_data_entry,
            &self.entries.key_nrpn,
            &self.entries.key_rpn,
        ) else {
            return;
        };
        let next = MidiFlags {
            data_entry_as_cc: tbl.raw_get::<bool>(k_de).unwrap_or(false),
            nrpn_as_cc: tbl.raw_get::<bool>(k_nrpn).unwrap_or(false),
            rpn_as_cc: tbl.raw_get::<bool>(k_rpn).unwrap_or(false),
        };
        if next != self.midi_flags {
            self.midi_flags = next;
            if let Some(rt) = &self.runtime {
                rt.set_midi_flags(next);
            }
        }
    }

    /// Runs `running` in a free slot; a resident start first resets the
    /// slot's coroutine to `start`.
    fn take(
        &mut self,
        running: Running,
        start: Option<(Function, First)>,
        context: u64,
    ) -> Option<CoId> {
        let residents = COROUTINES.min(self.slots.len());
        let (lo, hi) = if start.is_some() {
            (0, residents)
        } else {
            (residents, self.slots.len())
        };
        let free = busy_find_free(&self.busy, lo, hi);
        let Some((i, slot)) = free.and_then(|i| Some((i, self.slots.get_mut(i)?))) else {
            self.faults.no_coroutine += 1;
            return None;
        };
        if let Some((function, first)) = start {
            slot.resident.as_ref()?.reset(function).ok()?;
            slot.first = first;
        }
        let index = u16::try_from(i).ok()?;
        busy_set(&mut self.busy, i);
        slot.generation = slot.generation.wrapping_add(1);
        slot.waits = 0;
        slot.waiting = false;
        slot.cb_id = 0;
        slot.running = running;
        slot.context = context;
        slot.ui = false;
        slot.used = 0;
        Some(CoId::new(index, slot.generation))
    }

    /// Starts `function` on a resident coroutine; `ui` for a run the
    /// editor started, with [`UI_CHECKPOINTS`].
    fn begin(
        &mut self,
        function: Option<Function>,
        first: First,
        context: u64,
        ui: bool,
    ) -> Option<CoId> {
        let co = self.take(Running::Resident, Some((function?, first)), context)?;
        self.slot(co)?.ui = ui;
        Some(co)
    }

    fn slot(&mut self, co: CoId) -> Option<&mut Slot> {
        self.slots
            .get_mut(usize::from(co.index()))
            .filter(|s| s.generation == co.generation() && !matches!(s.running, Running::Idle))
    }

    /// Monotonic UI dirty counters (O(1), zero allocations on the audio thread).
    #[must_use]
    pub fn ui_revisions(&self) -> UiRevisions {
        self.with_reads(UiRevisions::default(), ui::Reads::revisions)
    }

    /// Monotonic revision at which widget `n` (0-based) was last modified.
    #[must_use]
    pub fn widget_revision(&self, n: u32) -> u64 {
        self.with_reads(0, |r| r.widget_revision(n))
    }

    /// Returns whether widget `n` (0-based) changed strictly after `since_rev`.
    #[must_use]
    pub fn widget_dirty_since(&self, n: u32, since_rev: u64) -> bool {
        self.widget_revision(n) > since_rev
    }

    fn with_reads<T>(&self, default: T, f: impl FnOnce(&ui::Reads) -> T) -> T {
        let _arena = self.arena.audio();
        self.reads.as_ref().map_or(default, f)
    }

    fn save_via(
        &mut self,
        f: fn(&Lua, &mut [u8]) -> Option<usize>,
        out: &mut [u8],
    ) -> Option<usize> {
        let _run = probe::Run::start();
        let _arena = self.arena.audio();
        self.clear_host_global();
        self.gc_steps_left = 4;
        self.checkpoints.store(0, Ordering::Relaxed);
        f(self.lua.as_ref()?, out)
    }

    /// Moves the coroutines the run queued into slots, preserving exact FIFO
    /// start order across deferred `spawn()` threads and pre-registered `run()`
    /// slots suspended on their first yield.
    fn collect_spawned(&mut self, context: u64, ui: bool) {
        if self
            .entries
            .spawned
            .as_ref()
            .is_none_or(|q| q.raw_len() == 0)
        {
            return;
        }
        let Some(queued) = self.entries.spawned.take() else {
            return;
        };
        for n in 1..=queued.raw_len() {
            match queued.raw_get::<Value>(n) {
                Ok(Value::Thread(thread)) => {
                    let task_cb = next_task_cb_id(&mut self.next_cb_id);
                    let task_ctx = replace_callback_id(context, task_cb);
                    let Some(co) = self.take(Running::Spawned(thread), None, task_ctx) else {
                        continue;
                    };
                    if let Some(slot) = self.slot(co) {
                        slot.cb_id = task_cb;
                        slot.ui = ui;
                        slot.used = u32::from(ui);
                    }
                    if self.spawned.len() < self.spawned.capacity() {
                        self.spawned.push_back((co, None));
                    } else {
                        self.faults.no_coroutine += 1;
                        self.cancel(co);
                    }
                }
                Ok(Value::Table(item)) => {
                    if let (Ok(v_idx), Ok(v_micros), Ok(v_gen)) = (
                        item.raw_get::<Value>(1),
                        item.raw_get::<Value>(2),
                        item.raw_get::<Value>(3),
                    ) && let (Some(idx_f), Some(gen_f)) = (number(&v_idx), number(&v_gen))
                    {
                        let wait_us = match v_micros {
                            Value::Boolean(false) => Some(None),
                            other => number(&other).map(|m| Some(m.max(0.0) as u64)),
                        };
                        if let Some(wait_us) = wait_us {
                            let co = CoId::new(idx_f as u16, gen_f as u16);
                            if self.slot(co).is_none() {
                                continue;
                            }
                            if self.spawned.len() < self.spawned.capacity() {
                                self.spawned.push_back((co, wait_us));
                            } else {
                                self.faults.no_coroutine += 1;
                                self.cancel(co);
                            }
                            continue;
                        }
                    }
                    let (Ok(thread), Ok(micros)) =
                        (item.raw_get::<Thread>(1), item.raw_get::<f64>(2))
                    else {
                        continue;
                    };
                    let task_cb = next_task_cb_id(&mut self.next_cb_id);
                    let task_ctx = replace_callback_id(context, task_cb);
                    let Some(co) = self.take(Running::Spawned(thread), None, task_ctx) else {
                        continue;
                    };
                    if let Some(slot) = self.slot(co) {
                        slot.cb_id = task_cb;
                        slot.waiting = true;
                        slot.ui = ui;
                        slot.used = u32::from(ui);
                    }
                    if self.spawned.len() < self.spawned.capacity() {
                        self.spawned.push_back((co, Some(micros.max(0.0) as u64)));
                    } else {
                        self.faults.no_coroutine += 1;
                        self.cancel(co);
                    }
                }
                _ => {}
            }
        }
        let _ = queued.clear();
        self.entries.spawned = Some(queued);
    }

    /// Abandoned Lua frames never unwind their widget ownership.
    fn clear_route_scope(scopes: &Table, thread: &Thread) {
        if let Ok(scope) = scopes.raw_get::<Table>(thread) {
            let _ = scope.clear();
        }
    }
}

impl Machine for LuaMachine {
    fn start(&mut self, entry: u32, context: u64) -> Option<CoId> {
        let _run = probe::Run::start();
        let _arena = self.arena.audio();
        self.lua.as_ref()?;
        let effective_entry =
            if entry == Callbacks::WIDGET && std::mem::take(&mut self.load_into_slot_run) {
                Callbacks::LOAD_INTO_SLOT
            } else {
                entry
            };
        let callback = self
            .entries
            .callbacks
            .get(usize::try_from(effective_entry).ok()?)?
            .clone();
        let ui = std::mem::take(&mut self.widget_run);
        let co = self.begin(callback, First::Nothing, context, ui);
        if entry == Callbacks::INIT {
            self.init_co = co;
        }
        co
    }

    fn run(&mut self, co: CoId, host: &mut dyn HostApi) -> Step {
        let _run = probe::Run::start();
        let _arena = self.arena.audio();
        let idx = usize::from(co.index());
        let (context, ui, used, slot_cb_id, first, resident, thread) =
            {
                if self.lua.is_none() || self.host.is_none() || self.entries.globals.is_none() {
                    return Step::Done;
                }
                let Some(slot) = self.slots.get_mut(idx).filter(|s| {
                    s.generation == co.generation() && !matches!(s.running, Running::Idle)
                }) else {
                    return Step::Done;
                };
                if slot.ui && slot.used > 0 && self.block_left.is_zero() {
                    return Step::Yield;
                }
                slot.waiting = false;
                let first = std::mem::take(&mut slot.first);
                let resident = matches!(slot.running, Running::Resident);
                let thread = match &slot.running {
                    Running::Spawned(thread) => Some(thread.clone()),
                    Running::Resident => slot.resident.take(),
                    Running::Idle => None,
                };
                let Some(thread) = thread else {
                    return Step::Done;
                };
                (
                    slot.context,
                    slot.ui,
                    slot.used,
                    slot.cb_id,
                    first,
                    resident,
                    thread,
                )
            };
        self.runs = self.runs.wrapping_add(1);
        let mem_before = self.lua.as_ref().map_or(0, Lua::used_memory);
        let from = if ui && used > 1 {
            used
        } else if ui {
            0
        } else {
            UI_CHECKPOINTS - CHECKPOINTS
        };
        if ui {
            self.checkpoints.store(from, Ordering::Relaxed);
        }
        SLICED.with(|s| s.set(false));
        RUN_DEPTH.with(|d| d.set(0));
        let began = ui.then(std::time::Instant::now);
        DEADLINE.with(|d| d.set(began.map(|t| t + self.block_left.max(MIN_SLICE))));
        let _mode = RunMode;
        interrupt::begin_audio_budget(from, UI_CHECKPOINTS, ui);
        interrupt::set_past(false);
        interrupt::set_stride(if ui { SLICE_STRIDE } else { interrupt::STRIDE });

        let need_host_install = !self.host_installed;
        let (resumed, midi_dirty, has_spawned, installed_now) = {
            let (Some(lua), Some(call), Some(globals)) = (
                self.lua.as_ref(),
                self.host.as_ref(),
                self.entries.globals.as_ref(),
            ) else {
                return Step::Done;
            };
            let mut lent = bridge::Lent {
                host,
                slots: &mut self.slots,
                busy: &mut self.busy,
                faults: &mut self.faults,
                next_cb_id: &mut self.next_cb_id,
                text_out: &mut self.text_out,
                midi_flags: &mut self.midi_flags,
                midi_dirty: false,
                has_spawned: false,
                base_context: context,
                context,
                ui,
                active_cb_id: slot_cb_id,
            };
            let key_host = self.entries.key_host.as_ref();
            let key_editing = self.entries.key_editing.as_ref();
            let mut installed_now = false;
            let resumed = bridge::lend(&mut lent, || {
                if need_host_install {
                    set_run_globals(lua, globals, key_host, call, key_editing, ui, ui)?;
                    installed_now = true;
                } else if ui {
                    set_editing_global(lua, globals, key_editing, true)?;
                }
                let result = match first {
                    First::Nothing => thread.resume::<Value>(()),
                    First::Control(id, value) => thread.resume::<Value>((id, value)),
                    First::ControlMod(id, scale, m) => thread.resume::<Value>((id, scale, m)),
                };
                if ui {
                    set_editing_global(lua, globals, key_editing, false)?;
                }
                result
            });
            (resumed, lent.midi_dirty, lent.has_spawned, installed_now)
        };
        if installed_now {
            self.host_installed = true;
        }
        if let Some(began) = began {
            self.block_left = self.block_left.saturating_sub(began.elapsed());
        }
        DEADLINE.with(|d| d.set(None));
        RUN_DEPTH.with(|d| d.set(0));
        let sliced = SLICED.with(std::cell::Cell::take);
        let audio_timed_out = interrupt::take_audio_timeout();
        if midi_dirty && let Some(rt) = &self.runtime {
            rt.set_midi_flags(self.midi_flags);
        }
        if has_spawned {
            self.collect_spawned(context, ui);
        }
        let step = if audio_timed_out {
            if let Some(scopes) = &self.entries.route_scopes {
                Self::clear_route_scope(scopes, &thread);
            }
            self.faults.bad_code += 1;
            use std::fmt::Write;
            self.faults.last_error.clear();
            let _ = self.faults.last_error.write_str("script ran too long");
            Step::Done
        } else {
            match resumed {
                Ok(val) => match (val, thread.status()) {
                    (Value::Nil, ThreadStatus::Resumable) if sliced => {
                        let spent = self.checkpoints.load(Ordering::Relaxed);
                        if let Some(slot) = self.slot(co) {
                            slot.used = spent;
                        }
                        Step::Yield
                    }
                    (waited, ThreadStatus::Resumable) => {
                        if let Some(slot) = self.slot(co).filter(|_| ui) {
                            slot.used = 1;
                        }
                        Step::Wait(number(&waited).unwrap_or(0.0).max(0.0) as u64)
                    }
                    (_, _) => Step::Done,
                },
                Err(e) => {
                    if let Some(scopes) = &self.entries.route_scopes {
                        Self::clear_route_scope(scopes, &thread);
                    }
                    self.faults.bad_code += 1;
                    use std::fmt::Write;
                    self.faults.last_error.clear();
                    let _ = write!(self.faults.last_error, "{e}");
                    Step::Done
                }
            }
        };
        if let Some(slot) = self.slots.get_mut(idx) {
            if resident {
                slot.resident = Some(thread);
            }
            if slot.generation == co.generation() {
                match step {
                    Step::Wait(_) => {
                        slot.waiting = true;
                    }
                    Step::Done => {
                        slot.running = Running::Idle;
                        slot.cb_id = 0;
                        slot.waiting = false;
                        busy_clear(&mut self.busy, idx);
                    }
                    Step::Yield => {}
                }
            }
        }
        if let Some(lua) = &self.lua {
            if step == Step::Done && self.init_co == Some(co) {
                self.init_co = None;
                let _ = lua.gc_collect();
                self.gc_steps_left = 0;
            } else if lua.used_memory() > mem_before {
                self.gc_steps_left = 4;
            }
        }
        step
    }

    fn cancel(&mut self, co: CoId) {
        let _arena = self.arena.audio();
        let idx = usize::from(co.index());
        if let Some(slot) = self
            .slots
            .get_mut(idx)
            .filter(|s| s.generation == co.generation() && !matches!(s.running, Running::Idle))
        {
            let thread = match &slot.running {
                Running::Resident => slot.resident.as_ref(),
                Running::Spawned(thread) => Some(thread),
                Running::Idle => None,
            };
            if let (Some(scopes), Some(thread)) = (&self.entries.route_scopes, thread) {
                Self::clear_route_scope(scopes, thread);
            }
            slot.running = Running::Idle;
            slot.cb_id = 0;
            slot.waiting = false;
            busy_clear(&mut self.busy, idx);
        }
    }

    fn context(&self, co: CoId) -> Option<u64> {
        self.slots
            .get(usize::from(co.index()))
            .filter(|s| s.generation == co.generation() && !matches!(s.running, Running::Idle))
            .map(|s| s.context)
    }

    fn is_running(&self, matches: &dyn Fn(u64) -> bool) -> bool {
        for (w, &bits) in self.busy.iter().enumerate() {
            let mut m = bits;
            while m != 0 {
                let b = m.trailing_zeros() as usize;
                let idx = (w << 6) + b;
                if let Some(s) = self.slots.get(idx)
                    && !matches!(s.running, Running::Idle)
                    && matches(s.context)
                {
                    return true;
                }
                m &= m - 1;
            }
        }
        false
    }

    fn wait_epoch(&self, co: CoId) -> Option<u32> {
        self.slots
            .get(usize::from(co.index()))
            .filter(|s| s.generation == co.generation() && !matches!(s.running, Running::Idle))
            .map(|s| s.waits)
    }

    fn stop_wait(&mut self, matches: &dyn Fn(u64) -> bool, _rest: bool) -> Option<(CoId, u32)> {
        for (w, &bits) in self.busy.iter().enumerate() {
            let mut m = bits;
            while m != 0 {
                let b = m.trailing_zeros() as usize;
                let i = (w << 6) + b;
                if let Some(slot) = self.slots.get_mut(i)
                    && !matches!(slot.running, Running::Idle)
                    && slot.waiting
                    && matches(slot.context)
                {
                    let index = u16::try_from(i).ok()?;
                    slot.waiting = false;
                    slot.waits = slot.waits.wrapping_add(1);
                    return Some((CoId::new(index, slot.generation), slot.waits));
                }
                m &= m - 1;
            }
        }
        None
    }

    fn spawned(&mut self) -> Option<(CoId, Option<u64>)> {
        self.spawned.pop_front()
    }

    fn faults(&self) -> Faults {
        self.faults
    }

    fn begin_block(&mut self) {
        self.block_left = SLICE;
        if self.gc_steps_left == 0 {
            return;
        }
        self.gc_steps_left -= 1;
        let _arena = self.arena.audio();
        if let Some(lua) = &self.lua {
            let _ = lua.gc_step();
        }
    }

    fn control(&mut self, id: i32, value: f64, context: u64) -> Option<CoId> {
        let _run = probe::Run::start();
        let _arena = self.arena.audio();
        self.lua.as_ref()?;
        self.begin(
            self.entries.control.clone(),
            First::Control(id, value),
            context,
            true,
        )
    }

    fn control_has_route_base(&self, id: i32) -> bool {
        let _arena = self.arena.load();
        self.entries
            .controls
            .as_ref()
            .and_then(|controls| controls.raw_get::<Table>(i64::from(id) + 1).ok())
            .is_some_and(|control| matches!(control.raw_get("__restored"), Ok(true)))
    }

    fn control_mod(&mut self, id: i32, scale: f64, m: f64, context: u64) -> Option<CoId> {
        let _run = probe::Run::start();
        let _arena = self.arena.audio();
        self.lua.as_ref()?;
        self.begin(
            self.entries.control_mod.clone(),
            First::ControlMod(id, scale, m),
            context,
            true,
        )
    }

    fn stage_widget(&mut self, n: u32, value: f64, cell: Option<u32>) {
        let _arena = self.arena.audio();
        self.widget_run = true;
        self.gc_steps_left = 4;
        if n == LOAD_INTO_SLOT_WIDGET {
            self.load_into_slot_run = true;
            if let (Some(g), Some(key)) = (&self.entries.globals, &self.entries.key_load_into_slot)
            {
                let _ = g.raw_set(key, value);
            }
            return;
        }
        self.load_into_slot_run = false;
        if let Some(lua) = &self.lua {
            let g = lua.globals();
            let _ = g.raw_set("__widget", i64::from(n) + 1);
            let _ = g.raw_set("__widget_value", value);
            let _ = g.raw_set("__widget_cell", cell.map(|c| i64::from(c) + 1));
        }
    }

    fn stage_widget_text(&mut self, n: u32, text: &str) {
        let _arena = self.arena.audio();
        self.widget_run = true;
        self.gc_steps_left = 4;
        if let Some(lua) = &self.lua {
            let g = lua.globals();
            let _ = g.raw_set("__widget", i64::from(n) + 1);
            let _ = g.raw_set("__widget_text", text);
        }
    }

    fn widget(&self, n: u32) -> Option<kontra_vm::WidgetLook> {
        self.with_reads(None, |r| r.widget(n))
    }

    fn widget_saved_value(&self, n: u32) -> Option<f64> {
        self.with_reads(None, |r| r.widget_saved_value(n))
    }

    fn widget_cells(&self, n: u32, out: &mut [f64]) -> bool {
        self.with_reads(false, |r| r.cells(n, out))
    }

    fn widget_text(&self, n: u32, out: &mut Text) -> bool {
        self.with_reads(false, |r| r.text(n, out))
    }

    fn widget_image(&self, n: u32, out: &mut Text) -> bool {
        self.with_reads(false, |r| r.image(n, out))
    }

    fn widget_item(&self, n: u32, i: u32, out: &mut Text) -> bool {
        self.with_reads(false, |r| r.item_text(n, i, out))
    }

    fn own_page(&self) -> Option<Box<dyn std::any::Any + Send>> {
        Some(Box::new(ui::read(self.lua.as_ref()?)))
    }

    fn runs(&self) -> u32 {
        self.runs
    }

    fn ui_revisions(&self) -> (u64, u64, u64) {
        let r = self.ui_revisions();
        (r.rev, r.geom_rev, r.page_rev)
    }

    fn widget_geom(&self, n: u32) -> Option<kontra_vm::WidgetGeom> {
        self.with_reads(None, |r| r.widget_geom(n))
    }

    fn page_geom(&self) -> Option<kontra_vm::PageGeom> {
        self.with_reads(None, ui::Reads::page_geom)
    }

    fn save_state(&mut self, out: &mut [u8]) -> Option<usize> {
        self.save_via(save::state, out)
    }

    fn take_file(&mut self, out: &mut [u8]) -> Option<usize> {
        self.save_via(save::file, out)
    }

    fn sync_external(&mut self, sync: kontra_vm::ExternalSync) {
        let _arena = self.arena.audio();
        self.clear_host_global();
        let Some(f) = &self.entries.sync_external else {
            return;
        };
        let args: (i64, i64, i64, i64, i64, f64) = match sync {
            kontra_vm::ExternalSync::Group { group, kind, value } => {
                (0, group as i64, i64::from(kind), 0, 0, value)
            }
            kontra_vm::ExternalSync::Bus { bus, kind, value } => {
                (1, bus as i64, i64::from(kind), 0, 0, value)
            }
            kontra_vm::ExternalSync::EffectBypass {
                rack,
                owner,
                slot,
                bypassed,
            } => (
                2,
                i64::from(rack),
                owner as i64,
                i64::from(slot),
                0,
                if bypassed { 1.0 } else { 0.0 },
            ),
            kontra_vm::ExternalSync::EffectParam {
                rack,
                owner,
                slot,
                param,
                value,
            } => (
                3,
                i64::from(rack),
                owner as i64,
                i64::from(slot),
                i64::from(param),
                value,
            ),
            kontra_vm::ExternalSync::AmpEnv {
                group,
                stage,
                value,
            } => (4, group as i64, i64::from(stage), -1, 0, value),
            kontra_vm::ExternalSync::Lfo {
                group,
                lfo,
                kind,
                value,
            } => (5, group as i64, lfo as i64, i64::from(kind), 0, value),
            kontra_vm::ExternalSync::ModRoute {
                group,
                route,
                is_bypass,
                value,
            } => (
                6,
                group as i64,
                route as i64,
                i64::from(is_bypass),
                0,
                value,
            ),
        };
        if f.call::<()>(args).is_ok() {
            self.runs = self.runs.wrapping_add(1);
            self.gc_steps_left = 4;
        }
    }

    fn reset_state(&mut self) {
        let _arena = self.arena.audio();
        self.clear_host_global();
        self.block_left = std::time::Duration::ZERO;
        self.widget_run = false;
        self.load_into_slot_run = false;
        self.spawned.clear();
        if let Some(q) = &self.entries.spawned {
            let _ = q.clear();
        }
        if let Some(f) = &self.entries.reset_runtime {
            self.checkpoints.store(0, Ordering::Relaxed);
            let _ = f.call::<()>(());
        }
    }
}

/// Sets `__host` (and optionally `__editing`) using pre-interned keys in a
/// single memory-limit suspension to avoid per-resume `&str` hashing and
/// redundant `__editing = false` writes on audio-thread callbacks.
fn set_run_globals(
    lua: &Lua,
    globals: &Table,
    key_host: Option<&mlua::LuaString>,
    host_value: impl mlua::IntoLua,
    key_editing: Option<&mlua::LuaString>,
    editing_value: bool,
    write_editing: bool,
) -> mlua::Result<()> {
    let limit = lua.set_memory_limit(0)?;
    let set = match key_host {
        Some(k) => globals.raw_set(k, host_value),
        None => globals.raw_set("__host", host_value),
    };
    let set_edit = if write_editing {
        match key_editing {
            Some(k) => globals.raw_set(k, editing_value),
            None => globals.raw_set("__editing", editing_value),
        }
    } else {
        Ok(())
    };
    lua.set_memory_limit(limit)?;
    set.and(set_edit)
}

/// Updates only `__editing` while `__host` stays lazily installed across runs.
fn set_editing_global(
    lua: &Lua,
    globals: &Table,
    key_editing: Option<&mlua::LuaString>,
    editing_value: bool,
) -> mlua::Result<()> {
    let limit = lua.set_memory_limit(0)?;
    let set_edit = match key_editing {
        Some(k) => globals.raw_set(k, editing_value),
        None => globals.raw_set("__editing", editing_value),
    };
    lua.set_memory_limit(limit)?;
    set_edit
}

/// A Lua number, whichever way the state holds it.
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_vm::HostValue;

    /// Runs `co` to its end. A script run has a wall-clock slice: on a busy
    /// machine it may yield and go on in the next block, as the host resumes it.
    macro_rules! finish {
        ($m:expr, $co:expr, $host:expr) => {{
            let co = $co;
            let mut step = $m.run(co, $host);
            while step == Step::Yield {
                $m.begin_block();
                step = $m.run(co, $host);
            }
            step
        }};
    }

    /// Luau bytes one event allocates, the GC stopped so nothing it frees
    /// hides them: Luau carves small objects out of 16 KB pages, so a
    /// counting allocator sees only about one allocation in fifty.
    fn bytes_per_event(
        m: &mut LuaMachine,
        mut event: impl FnMut(&mut LuaMachine) -> Option<CoId>,
    ) -> f64 {
        struct Host;
        impl HostApi for Host {
            fn call(&mut self, _: HostCall<'_>) -> HostValue {
                HostValue::Int(1)
            }
        }
        let mut once = |m: &mut LuaMachine| -> bool {
            // Reset the per-block UI slice before every callback (just like
            // the audio thread's `begin_block`) so `block_left` does not decay
            // to `MIN_SLICE` (100 µs) over 1000 back-to-back iterations.
            m.block_left = SLICE;
            let co = event(m).expect("a free coroutine");
            let mut yielded = false;
            // An editor run may still yield at its wall-clock slice under heavy
            // parallel CPU contention; the engine resumes it next block.
            while m.run(co, &mut Host) == Step::Yield {
                yielded = true;
                m.block_left = SLICE;
            }
            yielded
        };
        let lua = m.lua.clone().expect("a state");
        let _ = lua.gc_collect();
        // Warm the resident coroutine stacks AFTER `gc_collect()` — never call
        // `gc_collect()` again before measuring, because Luau's GC shrinks
        // idle coroutine stacks (`luaD_shrinkstack`) and the very next deeper
        // callback would immediately regrow the stack (+1968 B).
        for _ in 0..100 {
            once(m);
        }
        // Under extreme parallel test contention an OS scheduling preemption
        // longer than `SLICE` (500 µs) can trigger a one-time Luau coroutine
        // yield stack growth (224 B). Retry the measurement window cleanly if
        // any iteration was wall-clock preempted so the zero-alloc invariant
        // stays strict (`0.0`) without flaking under load.
        let mut last = 0.0;
        for _attempt in 0..5 {
            lua.gc_stop();
            let before = lua.used_memory();
            let mut preempted = false;
            for _ in 0..1000 {
                preempted |= once(m);
            }
            let after = lua.used_memory();
            lua.gc_restart();
            last = (after as f64 - before as f64) / 1000.0;
            if !preempted || last == 0.0 {
                return last;
            }
            // Re-settle steady-state stacks without shrinking before retry.
            for _ in 0..16 {
                once(m);
            }
        }
        last
    }

    /// Starting a callback (a note, a control change, a connection's move)
    /// takes a resident coroutine and passes its arguments on the first
    /// resume: no Luau object is made for it.
    #[test]
    fn starting_a_callback_makes_no_luau_object() {
        let source = "last = 0
            local k = Knob('k', 0, 0, 100)
            k.changed = function(self) last = self.value end
            function onNote(e) last = e.note end";
        let mut m = compile(source, &[], &[]).unwrap().lua_machine();
        let init = m.start(Callbacks::INIT, 0).unwrap();
        while let Step::Wait(_) = m.run(init, &mut Log(Vec::new())) {}
        let note = bytes_per_event(&mut m, |m| m.start(Callbacks::NOTE, 0));
        let control = bytes_per_event(&mut m, |m| m.control(0, 42.0, 0));
        let moved = bytes_per_event(&mut m, |m| m.control_mod(0, 0.5, 0.25, 0));
        assert_eq!(
            (control, moved),
            (0.0, 0.0),
            "bytes per control change, move"
        );
        // A note's only object is the event table `onNote(e)` receives,
        // fresh per note as in UVIScript (a script may keep it).
        assert!(note <= 320.0, "{note} bytes per note");
    }

    struct Log(Vec<(Action, Vec<i64>)>);

    impl HostApi for Log {
        fn call(&mut self, call: HostCall<'_>) -> HostValue {
            self.0.push((call.action, call.ints.to_vec()));
            HostValue::Int(7)
        }
    }

    /// UVIWorkstation 4.0.9's own laws: its prelude's 5.1 names, a Table
    /// read or write outside 1..size and an
    /// oscillator's `sampleInfo`. VWinds Clarinet A's script
    /// faulted on each.
    #[test]
    fn uvi_compat_names_table_edges_and_sample_info_answer_as_uviworkstation() {
        let tree = "return {params={},db=0,pan=0,modulations={},layers={{params={},keygroups={
            {params={},oscillators={{params={SamplePath='./../S/a-vel3.flac',BaseNote='49'}}}}}}}}";
        let source = "local n = 0
            for _ in string.gfind('a b', '%a') do n = n + 1 end
            assert(n == 2 and table.getn({1, 2}) == 2 and math.pow(2, 3) == 8 and math.mod(7, 3) == 1)
            local t = Table('t', 4, 0.5, 0, 1)
            t:setValue(0, 9) t:setValue(5, 9) t:setValue(2, 0.75)
            assert(t:getValue(0) == 0.5 and t:getValue(5) == 0.5 and t:getValue(2) == 0.75)
            t:setRange(-1, 1) assert(t.min == -1 and t.max == 1 and t:getValue(0) == 0.5)
            t:setRange(0, 0.25) assert(t:getValue(0) == 0.25)
            local info = Program.layers[1].keygroups[1].oscillators[1].sampleInfo
            assert(info.name == 'a-vel3.flac' and info.basenote == 49)";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).expect("init");
        assert_eq!(finish!(m, co, &mut Log(Vec::new())), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
    }

    #[test]
    fn a_controller_route_moves_a_knob_within_its_range_and_runs_changed() {
        let tree = "return {params={},db=0,pan=0,layers={},modulations={
            {params={Name='Macro 7',Value='0',Bipolar='0'},mod=32768}}}";
        let source = "local m = Program.modulations['Macro 7']
            local k = Knob('drive', -10, -20, 20)
            k.changed = function(s) m:setParameter('Value', s.value) end";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let compiled = compile(source, &modules, &[]).unwrap();
        let mut m = compiled.machine();
        // Its own -10 is 0.25 of the range; +0.5 per unit puts 1.0 at 0.75
        // (10), and a ratio of -1 from the same -10 holds at the bottom
        // (-20): the route moves from the knob's value, not its own last.
        // A route is an editor run on a wall-clock slice: on a busy machine
        // it may yield and go on in the next block, as the host resumes it.
        let mut log = Log(Vec::new());
        for at in [0.5, -1.0] {
            let co = m.control_mod(1, 0.0, at, 0).expect("route");
            assert_eq!(finish!(m, co, &mut log), Step::Done);
        }
        assert_eq!(m.faults().bad_code, 0);
        let sent: Vec<i64> = (log.0.iter())
            .filter(|(a, _)| *a == Action::SetEventParArr)
            .map(|(_, ints)| ints[2] / 1_000_000)
            .collect();
        assert_eq!(sent, [10, -20]);
    }

    #[test]
    fn a_moved_widget_runs_its_changed_and_a_live_macro_sends_its_value() {
        let tree = "return {params={},db=0,pan=0,layers={},modulations={
            {params={Name='Macro 7',Value='0.25',Bipolar='0'},mod=32768}}}";
        let source = "local m = Program.modulations['Macro 7']
            local k = Knob('flutter', 0, 0, 1)
            k.changed = function(s) m:setParameter('Value', s.value) end";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let compiled = compile(source, &modules, &[]).unwrap();
        assert_eq!(compiled.controls(), ["Macro 7", "flutter"]);
        let mut m = compiled.machine();
        let sent = |log: &Log| -> Vec<Vec<i64>> {
            (log.0.iter())
                .filter(|(a, _)| *a == Action::SetEventParArr)
                .map(|(_, ints)| ints.clone())
                .collect()
        };
        // Init sends the saved value; moving the widget sends its own.
        let mut log = Log(Vec::new());
        let co = m.start(Callbacks::INIT, 0).expect("init");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(sent(&log), [vec![-1, 30, 250_000, 32768, 0]]);
        let mut log = Log(Vec::new());
        let co = m.control(1, 0.5, 0).expect("control");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
        assert_eq!(sent(&log), [vec![-1, 30, 500_000, 32768, 0]]);
    }

    /// VWinds' preset menu (`loadState` of a `.VHFPreset`) and Augmented
    /// Orchestra's arpeggiator presets (`loadData` of a JSON `.arp`), by
    /// paths relative to the script's folder: widgets take the preset's
    /// values and run `changed` after the call returns, paced over blocks,
    /// then `onLoad` gets its state and `done` runs.
    #[test]
    fn a_script_loads_its_banks_presets_and_data_by_relative_path() {
        let source = r#"
            local air = Knob('air', 0, 0, 100)
            local panel = OnOffButton('panel', false)
            local steps = Table('steps', 2, 0, 0, 1)
            local seen = 0
            air.changed = function(s) seen = s.value end
            local text = ''
            function onLoad(state) text = state.presetText end
            local landed = false
            local function studio()
                loadState('../Script/presets/Studio 1.VHFPreset', function(t)
                    assert(air.value == 66 and seen == 66 and text == 'Studio 1*' and t.success)
                    assert(panel.value == false)
                    assert(steps:getValue(1) == 0.5 and steps:getValue(2) == 1)
                    landed = true
                end)
            end
            function onNote()
                -- Once running, nothing lands within the call: its
                -- callbacks are paced.
                air.value, seen, text, landed = 0, 0, '', false
                studio()
                assert(air.value == 0 and seen == 0 and not landed)
            end
            function onRelease() assert(landed) end
            function onInit()
                local arp = nil
                -- In init the preset lands within the call.
                studio()
                assert(landed)
                local before = air.changed
                -- A changed that fails still runs on the next change.
                local fails = true
                air.changed = function(s) if fails then fails = false error('once') end seen = s.value end
                assert(not pcall(air.setValue, air, 1))
                air.value = 2
                assert(seen == 2)
                air.changed, air.value, seen = before, 0, 0
                loadData('./../JSON/Arp/Frames.arp', function(d) arp = d end)
                assert(arp.steps[2] == 5)
                loadData('missing.arp', function() error('called for a missing file') end)
                -- VWinds' preset arrows: assigning a menu's value runs its
                -- changed, but not from inside that changed.
                local menu = Menu{'preset', {'a', 'b', 'c'}}
                local runs = 0
                menu.changed = function(m) runs = runs + 1 m.value = 3 end
                menu.value = 2
                assert(runs == 1 and menu.value == 3 and menu.text == 'c')
                menu:setItem(1, menu:getText(3) .. '*')
                menu:addItem('d')
                assert(menu:getText(1) == 'c*' and menu:getText(4) == 'd')
            end"#;
        let modules = [
            ("__dir.lua".to_string(), "return \"Script\"".to_string()),
            (
                "__file/script/presets/studio 1.vhfpreset".to_string(),
                r#"return {values={["air"]="66",["panel"]="0",["steps"]="0,5 1"},state={["presetText"]="Studio 1*"}}"#.to_string(),
            ),
            (
                "__file/json/arp/frames.arp".to_string(),
                "return {data={steps={4,5}}}".to_string(),
            ),
        ];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).expect("init");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert!(m.spawned().is_none(), "init's preset landed in the call");
        let note = m.start(Callbacks::NOTE, 0).expect("note");
        assert_eq!(finish!(m, note, &mut log), Step::Done);
        // The preset's task, not started yet (UVI's `spawn`): its pace before
        // the first control, then one wait after the only control with a
        // changed (air).
        let (task, _) = m.spawned().expect("the preset lands in a task");
        let mut waits = 0;
        while let Step::Wait(_) = m.run(task, &mut log) {
            waits += 1;
        }
        assert_eq!(waits, 2, "its pace, then a wait after air's changed");
        let release = m.start(Callbacks::RELEASE, 0).expect("release");
        assert_eq!(finish!(m, release, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
    }

    /// A preset picked in the editor (VWinds' preset arrows) lands all its
    /// values in one resume of its task, after the move: paced, a control
    /// moved within the next 1.5 s was overwritten by the landing preset.
    #[test]
    fn a_preset_picked_by_a_control_lands_at_once() {
        let source = r#"
            local a = Knob('a', 0, 0, 100)
            local b = Knob('b', 0, 0, 100)
            a.changed = function() end
            b.changed = function() end
            local pick = Menu{'pick', {'-', 'Studio 1'}}
            pick.changed = function() loadState('../Script/presets/Studio 1.VHFPreset') end
            function onNote() assert(a.value == 66 and b.value == 7) end"#;
        let modules = [
            ("__dir.lua".to_string(), "return \"Script\"".to_string()),
            (
                "__file/script/presets/studio 1.vhfpreset".to_string(),
                r#"return {values={["a"]="66",["b"]="7"}}"#.to_string(),
            ),
        ];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let init = m.start(Callbacks::INIT, 0).expect("init");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, init, &mut log), Step::Done);
        let pick = m.control(2, 2.0, 0).expect("pick");
        assert_eq!(finish!(m, pick, &mut log), Step::Done);
        let (task, _) = m.spawned().expect("the preset lands in a task");
        // Not started yet (UVI's `spawn`): it first waits its pace, after
        // any slice that runs out (resumed in the next block).
        let mut step = m.run(task, &mut log);
        while step == Step::Yield {
            m.begin_block();
            step = m.run(task, &mut log);
        }
        assert!(matches!(step, Step::Wait(_)), "{step:?}");
        // The editor's slice may run out mid-preset (a valid yield, resumed in
        // the next block); a wait between its controls is the bug.
        let mut step = m.run(task, &mut log);
        while step == Step::Yield {
            m.begin_block();
            step = m.run(task, &mut log);
        }
        assert_eq!(step, Step::Done, "no wait between its controls");
        let note = m.start(Callbacks::NOTE, 0).expect("note");
        assert_eq!(finish!(m, note, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0, "{:?}", m.faults().last_error);
    }

    /// Editor status belongs to the coroutine: a control move waiting
    /// mid-callback does not make a preset a note loads land unpaced.
    #[test]
    fn a_preset_a_note_loads_is_paced_while_a_control_waits() {
        let source = r#"
            local a = Knob('a', 0, 0, 100)
            local b = Knob('b', 0, 0, 100)
            a.changed = function() end
            b.changed = function() end
            local slow = Knob('slow', 0, 0, 1)
            slow.changed = function() wait(1000) end
            function onNote() loadState('../Script/presets/Studio 1.VHFPreset') end"#;
        let modules = [
            ("__dir.lua".to_string(), "return \"Script\"".to_string()),
            (
                "__file/script/presets/studio 1.vhfpreset".to_string(),
                r#"return {values={["a"]="66",["b"]="7"}}"#.to_string(),
            ),
        ];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let init = m.start(Callbacks::INIT, 0).expect("init");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, init, &mut log), Step::Done);
        // A run past its block's budget yields; it goes on in the next block.
        let mut settle = |m: &mut Box<dyn Machine>, co| {
            let mut step = m.run(co, &mut log);
            while step == Step::Yield {
                m.begin_block();
                step = m.run(co, &mut log);
            }
            step
        };
        let slow = m.control(2, 1.0, 0).expect("slow");
        assert!(matches!(settle(&mut m, slow), Step::Wait(_)));
        let note = m.start(Callbacks::NOTE, 0).expect("note");
        assert_eq!(settle(&mut m, note), Step::Done);
        let (task, _) = m.spawned().expect("the preset lands in a task");
        assert!(
            matches!(settle(&mut m, task), Step::Wait(_)),
            "a note's preset waits between its controls"
        );
    }

    /// VWinds' Save/Load menu once the player picked a name: `saveState`
    /// keeps the preset for `loadState` and hands it out once for the host
    /// to write (`take_file`).
    #[test]
    fn a_script_preset_saved_loads_back_and_goes_out_once() {
        let source = r#"
            local air = Knob('air', 0, 0, 100)
            local panel = OnOffButton('panel', true)
            local text = 'mine'
            function onSave() return {presetText = text} end
            function onLoad(state) text = state.presetText end
            function onInit()
                air.value = 40
                saveState('Mine.VHFPreset', function(t) assert(t.success) end)
                air.value, panel.value, text = 0, false, ''
                local loaded = false
                loadState('Mine.VHFPreset', function() loaded = true end)
                assert(loaded and air.value == 40 and panel.value == true and text == 'mine')
            end"#;
        let mut m = compile(source, &[], &[]).unwrap().machine();
        assert!(!m.control_has_route_base(0));
        let mut log = Log(Vec::new());
        let co = m.start(Callbacks::INIT, 0).expect("init");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
        assert!(m.control_has_route_base(0));
        let mut room = [0u8; 4096];
        let len = m.take_file(&mut room).expect("the saved preset goes out");
        let file = std::str::from_utf8(&room[..len]).unwrap();
        assert!(file.starts_with("Mine.VHFPreset\nreturn {"), "{file}");
        assert!(file.contains(r#"["air"]=40"#), "{file}");
        assert!(m.take_file(&mut room).is_none(), "once");
    }

    #[test]
    fn a_projects_saved_state_wins_over_the_default_preset_init_loads() {
        let source = r#"
            local text = ''
            function onLoad(state) text = state.presetText end
            function onInit() loadState('default.VHFPreset') end
            function onNote() assert(text == 'Mine', text) end"#;
        let modules = [
            ("__dir.lua".to_string(), "return \"Script\"".to_string()),
            (
                "__file/script/default.vhfpreset".to_string(),
                r#"return {values={},state={["presetText"]="Default"}}"#.to_string(),
            ),
            (
                "__state.lua".to_string(),
                r#"return {presetText="Mine"}"#.to_string(),
            ),
        ];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let mut log = Log(Vec::new());
        let co = m.start(Callbacks::INIT, 0).expect("init");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        while let Some((task, _)) = m.spawned() {
            while let Step::Wait(_) = m.run(task, &mut log) {}
        }
        let note = m.start(Callbacks::NOTE, 0).expect("note");
        assert_eq!(finish!(m, note, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
    }

    #[test]
    fn added_and_cleared_menu_items_reach_the_editor() {
        let source = r#"local menu = Menu{'m', {'a'}}
            function onInit() menu:addItem('b') end"#;
        let mut m = compile(source, &[], &[]).unwrap().machine();
        let before = m.widget(0).map(|l| l.items);
        let co = m.start(Callbacks::INIT, 0).expect("init");
        assert_eq!(finish!(m, co, &mut Log(Vec::new())), Step::Done);
        assert_ne!(m.widget(0).map(|l| l.items), before);
        let mut text = Text::EMPTY;
        assert!(m.widget_item(0, 1, &mut text) && text.as_str() == "b");
        assert!(!m.widget_item(0, 2, &mut text));
    }

    #[test]
    fn set_value_runs_changed_only_on_a_change_but_a_users_move_always() {
        // W Strings Harmonic: linked buttons set each other.
        let source = "n = 0
            local a = OnOffButton('a', false)
            local b = OnOffButton('b', false)
            a.changed = function(s) n = n + 1; b:setValue(s.value) end
            b.changed = function(s) a:setValue(s.value) end
            local c = Knob('check', 0, 0, 1)
            c.changed = function(s) assert(n == 2, n) end";
        let compiled = compile(source, &[], &[]).unwrap();
        let mut m = compiled.machine();
        for (control, value) in [(0, 1.0), (0, 1.0), (2, 0.5)] {
            let co = m.control(control, value, 0).expect("control");
            assert_eq!(finish!(m, co, &mut Log(Vec::new())), Step::Done);
        }
        assert_eq!(m.faults().bad_code, 0);
    }

    #[test]
    fn a_failed_changed_runs_again_when_the_same_value_is_set_again() {
        // A preset's value whose `changed` failed stays retryable: the
        // same preset loaded again runs it.
        let source = "n = 0
            local k = Knob('k', 0, 0, 1)
            k.changed = function(s) n = n + 1; if n == 1 then error('first') end end
            local c = Knob('check', 0, 0, 1)
            c.changed = function()
                assert(not pcall(k.setValue, k, 0.5))
                k:setValue(0.5)
                assert(n == 2 and k.value == 0.5, n)
                k:setValue(0.5)
                assert(n == 2, n)
            end";
        let compiled = compile(source, &[], &[]).unwrap();
        let mut m = compiled.machine();
        let co = m.control(1, 0.5, 0).expect("control");
        assert_eq!(finish!(m, co, &mut Log(Vec::new())), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
    }

    #[test]
    fn a_note_callback_reaches_the_host() {
        let compiled =
            compile("function onNote(e) playNote(e.note + 7, 100) end", &[], &[]).unwrap();
        assert!(compiled.callbacks.note);
        let mut m = compiled.machine();
        let co = m.start(Callbacks::NOTE, 0).expect("start");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
        let actions: Vec<Action> = log.0.iter().map(|c| c.0).collect();
        assert!(actions.contains(&Action::IgnoreEvent), "{actions:?}");
        // No duration is UVI's -1: the note ends with the one that started the callback.
        assert_eq!(
            log.0.last().map(|c| c.1.clone()),
            Some(vec![14, 100, 0, -1])
        );
    }

    #[test]
    fn loading_has_a_larger_budget_than_callbacks() {
        let source =
            "for i = 1, 12000000 do end\nfunction onNote(e) for i = 1, 12000000 do end end";
        let compiled = compile(source, &[], &[]).expect("finite load fits the load budget");
        let mut machine = compiled.machine();
        let co = machine.start(Callbacks::NOTE, 0).expect("start");
        let mut host = Log(Vec::new());
        let _ = machine.run(co, &mut host);
        assert!(
            machine.faults().bad_code > 0,
            "callback must retain its smaller limit"
        );
    }

    #[test]
    fn an_editor_run_has_a_larger_budget_and_a_fault_keeps_its_text() {
        let source = "function onNote(e) for i = 1, 12000000 do end end\n\
                      function onWidget() for i = 1, 12000000 do end end";
        let compiled = compile(source, &[], &[]).expect("compiles");
        // A musical callback of that length faults, and says why and where.
        let mut machine = compiled.machine();
        let co = machine.start(Callbacks::NOTE, 0).expect("start");
        let _ = machine.run(co, &mut Log(Vec::new()));
        let faults = machine.faults();
        assert_eq!(faults.bad_code, 1);
        assert!(faults.last_error.as_str().contains("ran too long"));
        // The same work from the editor (a widget the user moved) fits.
        let mut machine = compiled.machine();
        machine.stage_widget(0, 0.0, None);
        let co = machine.start(Callbacks::NOTE, 0).expect("start");
        let _ = machine.run(co, &mut Log(Vec::new()));
        assert_eq!(machine.faults().bad_code, 0);
    }

    #[test]
    fn a_long_editor_run_yields_in_slices_and_finishes() {
        // A loop with a fixed count of safepoints per turn (calls into
        // `string`) must still be cut: the stride would phase-lock to a
        // safepoint Luau cannot yield at.
        let source = "function onNote(e) local s = 'a.b' for i = 1, 400000 do \
                      local x = string.sub(s, 1, string.find(s, '%.') - 1) .. tostring(i) end end";
        let compiled = compile(source, &[], &[]).expect("compiles");
        let mut machine = compiled.machine();
        machine.stage_widget(0, 0.0, None);
        let co = machine.start(Callbacks::NOTE, 0).expect("start");
        let mut slices = 0;
        loop {
            machine.begin_block();
            let step = machine.run(co, &mut Log(Vec::new()));
            slices += 1;
            if step != Step::Yield {
                assert_eq!(step, Step::Done);
                break;
            }
        }
        assert!(slices > 2, "{slices} slices");
        assert_eq!(machine.faults().bad_code, 0);
    }

    #[test]
    fn editor_slices_share_one_budget_per_block() {
        let source = "function onNote(e) for i = 1, 4000000 do local x = i * 2 end end";
        let compiled = compile(source, &[], &[]).expect("compiles");
        let mut machine = compiled.machine();
        machine.stage_widget(0, 0.0, None);
        let co = machine.start(Callbacks::NOTE, 0).expect("start");
        assert_eq!(machine.run(co, &mut Log(Vec::new())), Step::Yield);
        let ran = machine.runs();
        // The block's budget is spent: the next resume waits without running.
        assert_eq!(machine.run(co, &mut Log(Vec::new())), Step::Yield);
        assert_eq!(machine.runs(), ran);
        // A new block has budget again.
        machine.begin_block();
        let _ = machine.run(co, &mut Log(Vec::new()));
        assert_eq!(machine.runs(), ran + 1);
    }

    #[test]
    fn an_endless_comparator_under_sort_ends_with_a_runaway_fault() {
        // Inside `table.sort` Luau cannot yield: past the slice only the
        // count can end it (if preempted before entering `table.sort`, resume into it).
        let source = "function onNote(e) table.sort({2, 1}, function() while true do end end) end";
        let mut machine = compile(source, &[], &[]).expect("compiles").machine();
        machine.stage_widget(0, 0.0, None);
        let co = machine.start(Callbacks::NOTE, 0).expect("start");
        let mut step = Step::Yield;
        for _ in 0..4 {
            machine.begin_block();
            step = machine.run(co, &mut Log(Vec::new()));
            if step != Step::Yield {
                break;
            }
        }
        assert_eq!(step, Step::Done);
        assert_eq!(machine.faults().bad_code, 1);
        assert!(
            machine
                .faults()
                .last_error
                .as_str()
                .contains("ran too long")
        );
    }

    #[test]
    fn a_resume_from_wait_is_held_to_the_blocks_budget() {
        // Value 0 waits; value 1 spends the block's budget.
        let source = "function onNote(e) if __widget_value == 1 then \
                      for i = 1, 4000000 do local x = i * 2 end else wait(0) end end";
        let mut machine = compile(source, &[], &[]).expect("compiles").machine();
        machine.stage_widget(0, 0.0, None);
        let waiter = machine.start(Callbacks::NOTE, 0).expect("start");
        assert_eq!(machine.run(waiter, &mut Log(Vec::new())), Step::Wait(0));
        machine.stage_widget(0, 1.0, None);
        let hog = machine.start(Callbacks::NOTE, 0).expect("start");
        assert_eq!(machine.run(hog, &mut Log(Vec::new())), Step::Yield);
        let ran = machine.runs();
        // The block's budget is spent: the waiter's resume does not run.
        assert_eq!(machine.run(waiter, &mut Log(Vec::new())), Step::Yield);
        assert_eq!(machine.runs(), ran);
        machine.begin_block();
        assert_eq!(machine.run(waiter, &mut Log(Vec::new())), Step::Done);
    }

    #[test]
    fn matching_with_a_required_literal_gives_the_matchers_results_in_linear_time() {
        let source = r#"
            local function list(s, p, ...)
                local out = {}
                for a, b in string.gmatch(s, p) do out[#out + 1] = tostring(a) .. ":" .. tostring(b) end
                return table.concat(out, ",")
            end
            function onNote(e)
                assert(list("a/b/c.d", "(.-)/()") == "a:3,b:5")
                assert(list("a/b/", "(.-)/()") == "a:3,b:5")
                assert(list("x=1, y=22", "(%w+)=(%d+)") == "x:1,y:22")
                assert(list("abc", "x*") == ":nil,:nil,:nil,:nil")
                assert(list("one", "(.-)/()") == "")
                assert(string.find("a.b", "%.") == 2)
                assert(string.find("a/b", "(.-)/") == 1)
                assert(string.find("ab", "(.-)/") == nil)
                assert(string.find("a/b", "/", 3) == nil)
                assert(string.match("key=val", "(%w+)=") == "key")
                assert(string.match("keyval", "(%w+)=") == nil)
                assert(string.match("^x", "^%^x") == "^x")
                -- A long last piece with no delimiter: quadratic in the matcher.
                local long = "folder/" .. string.rep("name.wav*", 400)
                for i = 1, 200 do
                    local n = 0
                    for part, pos in string.gfind(long, "(.-)/()") do n = n + 1 end
                    assert(n == 1)
                end
            end"#;
        let compiled = compile(source, &[], &[]).expect("compiles");
        let mut machine = compiled.machine();
        let co = machine.start(Callbacks::NOTE, 0).expect("start");
        let began = std::time::Instant::now();
        let _ = machine.run(co, &mut Log(Vec::new()));
        assert_eq!(
            machine.faults().bad_code,
            0,
            "{}",
            machine.faults().last_error.as_str()
        );
        assert!(began.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn a_runaway_top_level_loop_fails_the_load() {
        assert!(compile("while true do end", &[], &[]).is_err());
        assert!(sample_loads("while true do end", &[], &[]).is_empty());
    }

    #[test]
    fn a_callback_allocates_from_the_arena_without_spilling() {
        let source = "function onNote(e) local t = {} for i = 1, 20000 do t[i] = {i} end end";
        let mut m = compile(source, &[], &[]).unwrap().machine();
        let before = alloc::spills();
        let co = m.start(Callbacks::NOTE, 0).expect("start");
        assert_eq!(finish!(m, co, &mut Log(Vec::new())), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
        assert_eq!(alloc::spills(), before);
    }

    /// Two layers; the second's keygroups made engine groups 3 and 4.
    const TREE: &str = "return {params={DisplayName='Horn'},db=0,pan=0,layers={
        {params={DisplayName='FX',Gain='1'},bus=1,keygroups={{params={},group=0}},
         busRouters={{params={Name='Send0',Gain='0.5'}}}},
        {params={DisplayName='Sustain',Gain='0'},bus=2,
         keygroups={{params={Gain='1'},group=3},{params={},group=nil},{params={},group=4}}}},
        auxs={{params={Name='Aux0',Gain='0.5'},bus=3,
         inserts={{params={Name='InsertFX0',Bypass='1'},fx={1,3,0},knobs={Time={{25,0,0,10,5}}}},
          {params={Name='InsertFX1'}},{params={Name='Rack',Bypass='1'},bus=5,dry=6}}}}}";

    fn run(source: &str, entry: u32) -> Log {
        let modules = [("__program.lua".to_string(), TREE.to_string())];
        let compiled = compile(source, &modules, &[]).unwrap();
        let mut m = compiled.machine();
        let co = m.start(entry, 0).expect("start");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
        log
    }

    #[test]
    fn layer_runs_follow_edits_and_preserve_duplicate_writes() {
        let log = run(
            "function onNote(e)
                assert(__group_run)
                local kg = Program.layers[2].keygroups
                playNote{e.note, 90, 0, layer=2}
                kg[1].group = 9
                kg[2].group = 9
                kg[3].group = 10
                removeLayerFromActiveIds(7, 2)
            end",
            Callbacks::NOTE,
        );
        let writes: Vec<_> = log
            .0
            .iter()
            .filter(|(a, _)| *a == Action::SetEventParArr)
            .map(|(_, args)| (args[2], args[3]))
            .collect();
        assert_eq!(writes, [(0, -1), (1, 3), (1, 4), (0, 9), (0, 9), (0, 10)]);
    }

    #[test]
    fn play_note_on_a_layer_allows_only_that_layers_groups() {
        let source = "assert(Program:getParameter('DisplayName') == 'Horn')
            function onNote(e) playNote{e.note, 90, 0, layer = findLayer('Sustain'), vol = 0.5} end";
        let log = run(source, Callbacks::NOTE);
        let groups: Vec<Vec<i64>> = log
            .0
            .iter()
            .filter(|(a, _)| *a == Action::SetEventParArr)
            .map(|(_, ints)| ints.clone())
            .collect();
        assert_eq!(
            groups,
            [vec![7, 10, 0, -1], vec![7, 10, 1, 3], vec![7, 10, 1, 4]]
        );
        assert!(
            log.0
                .iter()
                .any(|(a, ints)| *a == Action::ChangeVol && ints.first() == Some(&7))
        );
    }

    /// UVI's `setSampleOffset(id, ms)` moves where the new note's voices
    /// start, in microseconds, before they start.
    #[test]
    fn set_sample_offset_sets_the_notes_start_in_microseconds() {
        let source =
            "function onNote(e) local id = playNote(e.note, 90, 0) setSampleOffset(id, 123.5) end";
        let log = run(source, Callbacks::NOTE);
        assert!(
            log.0
                .iter()
                .any(|(a, ints)| *a == Action::SetEventPar && ints[..] == [7, 4096, 123_500])
        );
    }

    /// `fade2(new note, 0, 1, ms)`, VWinds' legato crossfade, fades the note
    /// in over `ms`; the fifth argument is a layer, not a kill.
    #[test]
    fn fade2_fades_a_new_note_in_over_its_time() {
        let source = "function onNote(e)
            local id = playNote(e.note, 90, 0)
            fade2(id, 0, 1, 250, 1)
            fade2(id, 0, 0, 0)
        end";
        let log = run(source, Callbacks::NOTE);
        let fades: Vec<_> = (log.0.iter())
            .filter(|(a, _)| matches!(a, Action::FadeIn | Action::FadeOut))
            .cloned()
            .collect();
        assert_eq!(
            fades,
            [
                (Action::FadeIn, vec![7, 250_000]),
                (Action::FadeOut, vec![7, 0, 0])
            ]
        );
    }

    #[test]
    fn the_load_pass_runs_onload_with_the_saved_state_and_records_its_samples() {
        let tree = "return {params={},db=0,pan=0,layers={{params={},keygroups={
            {params={},group=7,oscillators={{params={BaseNote='24'}},{params={}}}}}}}}";
        let state = "return {{name='Crescendo'}}";
        let source = "function onLoad(data)
            local osc = Program.layers[1].keygroups[1].oscillators[2]
            osc:setParameter('BaseNote', 36)
            wait(50)
            loadSample(osc, data[1].name .. '.wav')
        end";
        let modules = [
            ("__program.lua".to_string(), tree.to_string()),
            ("__state.lua".to_string(), state.to_string()),
        ];
        let load = SampleLoad {
            group: 7,
            slot: 1,
            path: "Crescendo.wav".into(),
            root: Some(36),
        };
        assert_eq!(sample_loads(source, &modules, &[]), vec![load]);
    }

    #[test]
    fn elements_keep_their_shape_when_their_containers_are_made_on_use() {
        // AO's _Engine/Part sets `layer.sends[i]`; an empty container is one table.
        let source = "local fx, sustain = Program.layers[1], Program.layers[2]
            assert(type(fx) == 'userdata' and fx.sends == fx.busRouters)
            fx.sends[1]:setParameter('Gain', 0.25)
            assert(fx.busRouters[1]:getParameter('Gain') == 0.25 and fx.busRouters[1].parent == fx)
            assert(#sustain.sends == 0 and #sustain.inserts == 0)
            assert(sustain.inserts == sustain.inserts and sustain:noSuchMethod() == nil)
            local list = sustain:getParameterConnections('Gain')
            assert(#list == 0 and list[1]:getParameter('Ratio') == 0)
            assert(sustain:getParameterConnections('Gain') == list)";
        run(source, Callbacks::INIT);
    }

    #[test]
    fn load_impulse_asks_the_host_for_the_inserts_convolution() {
        // VWinds' seats: `loadImpulse(virtSpaceInsert1.inserts[1], path, cb)`.
        let source = "local ok
            loadImpulse(Program.auxs[1].inserts[1], '../Samples/IRs/Seat_14.flac',
                function(task) ok = task.success end)
            assert(ok == true)";
        let log = run(source, Callbacks::INIT);
        let call = log.0.iter().find(|(a, _)| *a == Action::LoadImpulse);
        assert_eq!(call.map(|(_, ints)| ints.clone()), Some(vec![1, 3, 0]));
    }

    #[test]
    fn a_layers_play_mode_and_glide_reach_its_line() {
        // Augmented Orchestra's play mode menu and glide slider:
        // `Program.layers[i]:setParameter("PlayMode", v - 1)`, `"PortamentoTime"`.
        let tree = "return {params={},db=0,pan=0,auxs={},
            layers={{params={PlayMode='0'},line={2,1,4}}}}";
        let source = "Program.layers[1]:setParameter('PlayMode', 3)
            Program.layers[1]:setParameter('PortamentoTime', 0.25)
            Program.layers[1]:setParameter('PlayMode', 0)";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).expect("start");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        let sent: Vec<_> = (log.0.iter())
            .filter(|(a, _)| matches!(a, Action::VoiceLine | Action::GlideKnob))
            .map(|(_, i)| i.clone())
            .collect();
        // Mono Portamento: one note, legato, returns, slides while held,
        // from where the last slide got; then Poly: its own limit, no slide.
        assert_eq!(
            sent,
            [
                vec![2, 1, 1, 1, 1, 1, 1, 1],
                vec![1, 1, 250_000],
                vec![2, 1, 4, 0, 0, 0, 0, 1],
            ]
        );
    }

    #[test]
    fn an_lfos_shape_speed_and_sync_reach_its_copies() {
        // AO's LFO page: WaveFormType 3 (RampUp), a 4 Hz free speed, then
        // synced at 0.5 beats, then No Retrigger.
        let tree = "return {params={},db=0,pan=0,auxs={},layers={{params={},
            modulations={{params={Name='LFO 1',Freq='1',WaveFormType='0'},lfo={'LFO',{2,1}}}}}}}";
        let source = "local l = Program.layers[1].modulations['LFO 1']
            l:setParameter('WaveFormType', 3)
            l:setParameter('Freq', 4)
            l:setParameter('SyncToHost', true)
            l:setParameter('Freq', 0.5)
            l:setParameter('Retrigger', 0)";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).expect("start");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        let sent: Vec<_> = (log.0.iter())
            .filter(|(a, _)| *a == Action::LfoSet)
            .map(|(_, i)| [i[0], i[1], i[2], i[8], i[9], i[10]])
            .collect();
        assert_eq!(
            sent,
            [
                [2, 1, 3, 0, 1_000_000, 1],
                [2, 1, 3, 0, 4_000_000, 1],
                [2, 1, 3, 1, 4_000_000, 1],
                [2, 1, 3, 1, 500_000, 1],
                [2, 1, 3, 1, 500_000, 0],
            ]
        );
    }

    #[test]
    fn a_sampled_reverbs_time_prepares_its_response_again() {
        // VWinds' room size: `virtSpaceInsert1.inserts[1]:setParameter("Time", v)`.
        let tree = "return {params={},db=0,pan=0,layers={},auxs={{params={},bus=2,
            inserts={{params={Name='Room',Time='1'},fx={1,2,0},impulse={Time=1,PreDelay=2}}}}}}";
        let source = "Program.auxs[1].inserts[1]:setParameter('Time', 0.4)";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).expect("start");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        let call = log.0.iter().find(|(a, _)| *a == Action::ImpulseKnob);
        assert_eq!(
            call.map(|(_, i)| i.clone()),
            Some(vec![1, 2, 0, 1, 400_000])
        );
    }

    #[test]
    fn an_inserts_bypass_reaches_its_effect() {
        // AO's Space switch: `Program.auxs[1].inserts[1]:setParameter("Bypass", ...)`.
        let sent = |source: &str| {
            let log = run(source, Callbacks::INIT);
            let calls = log.0.iter().filter(|(a, _)| *a == Action::EffectBypass);
            calls.map(|(_, ints)| ints.clone()).collect::<Vec<_>>()
        };
        let on = "Program.auxs[1].inserts[1]:setParameter('Bypass', false)
            Program.auxs[1].inserts[2]:setParameter('Bypass', false)";
        assert_eq!(sent(on), [vec![1, 3, 0, 0]]);
        let off = "Program.auxs[1].inserts[1]:setParameter('Bypass', 1)";
        assert_eq!(sent(off), [vec![1, 3, 0, 1]]);
        // VWinds' reverb knob: a Gain insert's `Volume`.
        let log = run(
            "Program.auxs[1].inserts[1]:setParameter('Volume', 0.5)",
            Callbacks::INIT,
        );
        let gain = log.0.iter().find(|(a, _)| *a == Action::EffectGain);
        assert_eq!(
            gain.map(|(_, ints)| ints.clone()),
            Some(vec![1, 3, 0, 500_000])
        );
        // A mapped number: Time 4 is control 25 at 2.0, straight between points.
        let log = run(
            "Program.auxs[1].inserts[1]:setParameter('Time', 4)",
            Callbacks::INIT,
        );
        let field = log.0.iter().find(|(a, _)| *a == Action::EffectField);
        let field = field.map(|(_, ints)| ints.clone());
        assert_eq!(field, Some(vec![1, 3, 0, 25, 2000]));
        // A rack's Bypass shuts its wet bus and opens its dry one.
        let log = run(
            "Program.auxs[1].inserts[3]:setParameter('Bypass', true)",
            Callbacks::INIT,
        );
        let bus = |n: i64| {
            let mut sets = log.0.iter();
            let last = sets.rfind(|(a, ints)| *a == Action::BusVolume && ints.first() == Some(&n));
            last.and_then(|(_, ints)| ints.get(1).copied())
        };
        assert_eq!((bus(5), bus(6)), (Some(-200_000), Some(0)));
    }

    #[test]
    fn script_writes_move_rack_shares_and_address_the_correct_eq_slot() {
        let tree = "return {params={},db=0,pan=0,layers={{params={},inserts={
            {params={Mix='1'},rack_mix={3,4},bus=5,dry=6},
            {params={},routed_knobs={7,{2,{GainScale={{25,0,0,1,2}}}},
                {3,{GainScale={{25,0,0,1,3}},Freq5={{26,20,20,20000,20000}}}}}}
        }}}}";
        let source = "local i = Program.layers[1].inserts
            i[1]:setParameter('Mix', 0.25)
            i[2]:setParameter('Freq5', 2000)
            i[2]:setParameter('GainScale', 0.5)";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).unwrap();
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
        let calls = |action| {
            log.0
                .iter()
                .filter(|(a, _)| *a == action)
                .map(|(_, args)| args.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            calls(Action::EffectGain),
            [vec![1, 3, 0, 250_000], vec![1, 4, 0, 750_000]]
        );
        assert_eq!(
            calls(Action::EffectField),
            [
                vec![1, 7, 3, 26, 2_000_000],
                vec![1, 7, 2, 25, 1000],
                vec![1, 7, 3, 25, 1500],
            ]
        );
    }

    #[test]
    fn a_layers_fader_and_an_auxs_gain_are_bus_volumes() {
        // The fader leaves the groups at their own gain; muting silences them.
        let log = run("", Callbacks::INIT);
        let set = |log: &Log, action: Action, target: i64| {
            log.0
                .iter()
                .rev()
                .find(|(a, ints)| *a == action && ints.first() == Some(&target))
                .map(|(_, ints)| ints.get(1).copied())
        };
        let volume = |log: &Log, group: i64| set(log, Action::GroupVolume, group);
        assert_eq!(volume(&log, 3), Some(Some(0)));
        assert_eq!(set(&log, Action::BusVolume, 2), Some(Some(-200_000)));
        assert_eq!(set(&log, Action::BusVolume, 3), Some(Some(-6_021)));
        let muted = "Program.layers[2]:setParameter('Mute', true)";
        assert_eq!(
            volume(&run(muted, Callbacks::INIT), 4),
            Some(Some(-200_000))
        );
    }

    #[test]
    fn a_level_change_sends_only_the_levels_it_reaches() {
        // Init sends every level once; a change after it sends its own.
        let levels = |source: &str| {
            let log = run(source, Callbacks::INIT);
            let count = |action| log.0.iter().filter(|(a, _)| *a == action).count();
            let last = |action, target| {
                log.0
                    .iter()
                    .rev()
                    .find(|(a, ints)| *a == action && ints.first() == Some(&target))
                    .and_then(|(_, ints)| ints.get(1).copied())
            };
            let sent = [Action::GroupVolume, Action::GroupPan, Action::BusVolume].map(count);
            (
                sent,
                last(Action::GroupVolume, 3),
                last(Action::BusVolume, 2),
            )
        };
        let (init, ..) = levels("");
        let more = |sent: [usize; 3]| [0, 1, 2].map(|i| sent[i] - init[i]);
        let keygroup =
            "function onInit() Program.layers[2].keygroups[1]:setParameter('Gain', 0.5) end";
        let (sent, group, _) = levels(keygroup);
        assert_eq!((more(sent), group), ([1, 1, 0], Some(-6_021)));
        // Its bus, and its two keygroups that have groups.
        let layer = "function onInit() Program.layers[2]:setParameter('Mute', true) end";
        let (sent, group, bus) = levels(layer);
        assert_eq!(
            (more(sent), group, bus),
            ([2, 2, 1], Some(-200_000), Some(-200_000))
        );
    }

    #[test]
    fn a_routed_knob_keeps_its_restored_value_until_a_route_moves_it() {
        // Augmented Orchestra saves `MIDICurve_1=-0.99999899` where its
        // program's processor says -1: the route moves from the restored
        // value, and back to it exactly.
        let source = "local k = Knob('MIDICurve_1', 0, -1, 1)
            local c = Knob('check', 0, 0, 1)
            Knob{'ephemeral', 0, min=0, max=1, persistent=false}
            c.changed = function(s)
                if s.value == 1 then assert(k.value == -0.99999899, k.value)
                else assert(math.abs(k.value - 0.00000101) < 1e-12, k.value) end
            end";
        let saved = [
            "MIDICurve_1=-0.99999899".to_string(),
            "ephemeral=0.5".to_string(),
        ];
        let mut m = compile(source, &[], &saved).unwrap().machine();
        assert!(m.control_has_route_base(0));
        assert!(!m.control_has_route_base(1));
        assert!(!m.control_has_route_base(2));
        let mut log = Log(Vec::new());
        let co = m.start(Callbacks::INIT, 0).expect("start");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        // At rest, up by half the range, at rest again.
        for (at, check) in [(0.0, 1.0), (0.5, 0.0), (0.0, 1.0)] {
            let co = m.control_mod(0, 0.0, at, 0).expect("route");
            assert_eq!(finish!(m, co, &mut log), Step::Done);
            let co = m.control(1, check, 0).expect("check");
            assert_eq!(finish!(m, co, &mut log), Step::Done);
        }
        assert_eq!(m.faults().bad_code, 0, "{:?}", m.faults());
    }

    #[test]
    fn a_routed_knobs_changed_echoing_its_value_keeps_the_routes_base() {
        // Augmented Orchestra's linked layers: each curve knob's `changed`
        // sets both, itself too. At rest the route still comes back to the
        // restored -0.99999899, not the -1 it routed to.
        let source = "local ks = {}
            for i = 1, 2 do
                ks[i] = Knob('MIDICurve_' .. i, 0, -1, 1)
                ks[i].changed = function(s)
                    for j = 1, 2 do ks[j]:setValue(s.value, false) end
                end
            end
            local c = Knob('check', 0, 0, 1)
            c.changed = function() assert(ks[1].value == -0.99999899, ks[1].value) end";
        let saved = ["MIDICurve_1=-0.99999899".to_string()];
        let mut m = compile(source, &[], &saved).unwrap().machine();
        let mut log = Log(Vec::new());
        let co = m.start(Callbacks::INIT, 0).expect("start");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        let co = m.control_mod(0, 0.0, -0.5, 0).expect("route");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        let co = m.control_mod(0, 0.0, 0.0, 0).expect("rest");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        let co = m.control(2, 1.0, 0).expect("check");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0, "{:?}", m.faults());
    }

    #[test]
    fn a_main_thread_write_counts_even_though_coroutine_running_is_nil() {
        // In Luau 0.740 `coroutine.running()` is `nil` on the main thread
        // (script body load): writes there must still increment `__writes`.
        let source = "assert(coroutine.running() == nil)
            local k = Knob('k', 0.25, 0, 1)
            k:setValue(0.5)
            assert(rawget(k, '__writes') == 1, rawget(k, '__writes'))
            k.value = 0.75
            assert(rawget(k, '__writes') == 2, rawget(k, '__writes'))";
        let mut m = compile(source, &[], &[]).unwrap().machine();
        let mut log = Log(Vec::new());
        let co = m.start(Callbacks::INIT, 0).expect("start");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0, "{:?}", m.faults());
    }

    fn run_past_yields(m: &mut dyn Machine, co: CoId, host: &mut dyn HostApi) -> Step {
        loop {
            match m.run(co, host) {
                Step::Yield => m.begin_block(),
                step => return step,
            }
        }
    }

    #[test]
    fn overlapping_waiting_route_callbacks_keep_each_others_routing_ownership() {
        // Route A suspends in `wait()` inside `changed`; route B completes
        // while A is waiting; when A resumes and echoes its value, A is still
        // recognized as a routing owner so the route base (0.25) is preserved.
        let source = "local k = Knob('k', 0.25, 0, 1)
            k.changed = function(s)
                wait(10)
                s:setValue(s.value, false)
            end
            local c = Knob('check', 0, 0, 1)
            c.changed = function() assert(k.value == 0.25, k.value) end";
        let mut m = compile(source, &[], &[]).unwrap().lua_machine();
        let mut log = Log(Vec::new());
        let init = m.start(Callbacks::INIT, 0).expect("start");
        assert_eq!(run_past_yields(&mut m, init, &mut log), Step::Done);
        let a = m.control_mod(0, 0.0, 0.5, 0).expect("route a");
        assert!(matches!(
            run_past_yields(&mut m, a, &mut log),
            Step::Wait(_)
        ));
        let b = m.control_mod(0, 0.0, 0.25, 0).expect("route b");
        assert_eq!(run_past_yields(&mut m, b, &mut log), Step::Done);
        // A has already used a slice. Force its next resume to defer until
        // begin_block replenishes the shared budget.
        m.block_left = std::time::Duration::ZERO;
        assert_eq!(run_past_yields(&mut m, a, &mut log), Step::Done);
        let rest = m.control_mod(0, 0.0, 0.0, 0).expect("rest");
        while let Step::Wait(_) = run_past_yields(&mut m, rest, &mut log) {}
        let check = m.control(1, 1.0, 0).expect("check");
        assert_eq!(run_past_yields(&mut m, check, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0, "{:?}", m.faults());
    }

    #[test]
    fn cancelling_a_waiting_route_releases_widget_ownership_before_reuse() {
        let source = "local k = Knob('k', 0.25, 0, 1)
            local changes = 0
            k.changed = function()
                changes += 1
                if changes == 1 then wait(10) end
            end
            local s = Knob('set', 0, 0, 1)
            s.changed = function() k:setValue(0.75) end
            local c = Knob('check', 0, 0, 1)
            c.changed = function()
                assert(k.value == 0.75, k.value)
                assert(changes == 3, changes)
            end";
        let mut m = compile(source, &[], &[]).unwrap().machine();
        let mut log = Log(Vec::new());
        let init = m.start(Callbacks::INIT, 0).expect("start");
        assert_eq!(run_past_yields(m.as_mut(), init, &mut log), Step::Done);
        let route = m.control_mod(0, 0.0, 0.25, 0).expect("route");
        assert!(matches!(
            run_past_yields(m.as_mut(), route, &mut log),
            Step::Wait(_)
        ));
        m.cancel(route);
        let next = m.control_mod(0, 0.0, 0.375, 0).expect("next route");
        assert_eq!(next.index(), route.index());
        assert_eq!(run_past_yields(m.as_mut(), next, &mut log), Step::Done);
        let set = m.control(1, 1.0, 0).expect("set");
        assert_eq!(set.index(), route.index());
        assert_eq!(run_past_yields(m.as_mut(), set, &mut log), Step::Done);
        let rest = m.control_mod(0, 0.0, 0.0, 0).expect("rest");
        assert_eq!(run_past_yields(m.as_mut(), rest, &mut log), Step::Done);
        let check = m.control(2, 1.0, 0).expect("check");
        assert_eq!(run_past_yields(m.as_mut(), check, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0, "{:?}", m.faults());
    }

    #[test]
    fn an_incomplete_cancelled_owner_does_not_swallow_an_edit() {
        let source = "local k = Knob('k', 0, 0, 1)
            k.changed = function() changed = true end
            -- Model a cancelled scope whose owner was published without a generation.
            rawset(k, '__changing', {})";
        let mut m = compile(source, &[], &[]).unwrap().lua_machine();
        let mut log = Log(Vec::new());
        let set = m.control(0, 1.0, 0).expect("set");
        assert_eq!(run_past_yields(&mut m, set, &mut log), Step::Done);
        assert!(
            m.lua
                .as_ref()
                .unwrap()
                .globals()
                .get::<bool>("changed")
                .unwrap()
        );
    }

    #[test]
    fn a_script_write_of_the_routed_value_is_the_next_routes_base() {
        // Routed from 0.25 to 0.5, then the script sets 0.5 itself: a route
        // at rest leaves its 0.5, not the old base.
        let source = "local k = Knob('k', 0.25, 0, 1)
            local s = Knob('set', 0, 0, 1)
            s.changed = function() k:setValue(0.5) end
            local c = Knob('check', 0, 0, 1)
            c.changed = function() assert(k.value == 0.5, k.value) end";
        let mut m = compile(source, &[], &[]).unwrap().machine();
        let mut log = Log(Vec::new());
        let co = m.start(Callbacks::INIT, 0).expect("start");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        let co = m.control_mod(0, 0.0, 0.25, 0).expect("route");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.widget(0).unwrap().value, 0.5);
        let _ = probe::take();
        assert_eq!(m.widget_saved_value(0), Some(0.25));
        assert_eq!(probe::take().allocs, 0);
        let co = m.control(1, 1.0, 0).expect("set");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.widget_saved_value(0), Some(0.5));
        let co = m.control_mod(0, 0.0, 0.0, 0).expect("rest");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        let co = m.control(2, 1.0, 0).expect("check");
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0, "{:?}", m.faults());
    }

    #[test]
    fn a_saved_widget_restored_after_init_sets_a_connections_route() {
        let tree = "return {params={},db=0,pan=0,layers={{params={},keygroups={
            {params={},group=0,links={2,1}}}}},
            connections={{'@MIDI CC 1','Gain',0,43,1},{'$Program/LFO 1','Pan',1,42,-0.5}}}";
        let source = "local kg = Program.layers[1].keygroups[1]
            local pans = kg:getParameterConnections('Pan')
            assert(#pans == 1 and pans[1]:getParameter('Source') == '$Program/LFO 1')
            assert(#kg:getParameterConnections('Gain') == 1)
            local ratio
            for _, d in ipairs(pans[1].parameterDefinitions) do
                if d.name == 'Ratio' then ratio = d.id end
            end
            -- Built at its default; its saved 0.25 comes back after the body.
            local amount = Knob('Amount', 0, -1, 1)
            amount.changed = function(k) pans[1]:setParameter(ratio, k.value) end
            amount:changed()
            assert(amount.value == 0)
            assert(pans[1]:getParameter('Ratio') == 0)";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let saved = ["Amount=0.25".to_string()];
        let mut m = compile(source, &modules, &saved).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).expect("start");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
        // −0.5 a unit of ratio at the saved 0.25: the default 0 it was built
        // at was set before init too, so only the last amount reaches the host.
        let amounts: Vec<_> = (log.0.iter())
            .filter(|(a, _)| *a == Action::RouteAmount)
            .map(|(_, ints)| ints.clone())
            .collect();
        assert_eq!(amounts, [vec![42, -125_000]]);
    }

    #[test]
    fn a_connections_bypass_takes_its_route_amount_away_and_gives_it_back() {
        // A place holder (key −1) ahead of a bypassed route keeps the order.
        let tree = "return {params={},db=0,pan=0,layers={{params={},keygroups={
            {params={},group=0,links={1,2}}}}},
            connections={{'@VoiceParam Velocity','Freq',0.5,-1,1,false},{'@MIDI CC 1','Freq',0.5,7,1,true}}}";
        let source = "local c = Program.layers[1].keygroups[1]:getParameterConnections('Freq')
            assert(c[2]:getParameter('Source') == '@MIDI CC 1' and c[2]:getParameter('Bypass'))
            c[1]:setParameter('Bypass', true)
            c[2]:setParameter('Ratio', 0.25)
            c[2]:setParameter('Bypass', false)
            c[2]:setParameter('Bypass', true)";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).expect("start");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
        let amounts: Vec<_> = (log.0.iter())
            .filter(|(a, _)| *a == Action::RouteAmount)
            .map(|(_, ints)| ints.clone())
            .collect();
        // Set while loading: the route's last amount, bypassed, arrives at init.
        assert_eq!(amounts, [vec![7, 0]]);
        let live = "function onInit() c[2]:setParameter('Bypass', false) c[2]:setParameter('Bypass', true) end";
        let source = format!("{source}\n{live}");
        let mut m = compile(&source, &modules, &[]).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).expect("start");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        let amounts: Vec<_> = (log.0.iter())
            .filter(|(a, _)| *a == Action::RouteAmount)
            .map(|(_, ints)| ints.clone())
            .collect();
        assert_eq!(amounts, [vec![7, 0], vec![7, 250_000], vec![7, 0]]);
    }

    /// W Strings Harmonic's `changed` sets thousands of route amounts at
    /// once: each reaches the host and allocates nothing.
    #[test]
    fn a_callbacks_route_writes_allocate_nothing() {
        struct Routes(i64, usize);
        impl HostApi for Routes {
            fn call(&mut self, call: HostCall<'_>) -> HostValue {
                if call.action == Action::RouteAmount {
                    self.0 += call.ints.get(1).copied().unwrap_or(0);
                    self.1 += 1;
                }
                HostValue::Nothing
            }
        }
        let tree = "return {params={},db=0,pan=0,layers={{params={},keygroups={
            {params={},group=0,links={1,2}}}}},
            connections={{'@PitchBend','Pitch',2,7,1},{'@PitchBend','Pitch',2,8,1}}}";
        let source = "local cs = Program.layers[1].keygroups[1]:getParameterConnections('Pitch')
            local n = 1
            function onNote(e)
                for i = 1, n do
                    for _, c in ipairs(cs) do c:setParameter('Ratio', 0.5) end
                end
                n = 500
            end";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let mut host = Routes(0, 0);
        let init = m.start(Callbacks::INIT, 0).expect("init");
        assert_eq!(finish!(m, init, &mut host), Step::Done);
        host = Routes(0, 0);
        // A thousand writes allocate no more than two (the allocator sees
        // Luau's pages, so the first callback may take one).
        let mut note = |host: &mut Routes| {
            let _ = probe::take();
            let co = m.start(Callbacks::NOTE, 0).expect("note");
            assert_eq!(finish!(m, co, host), Step::Done);
            probe::take().allocs
        };
        let two = note(&mut host);
        assert_eq!((host.0, host.1), (2 * 500_000, 2));
        let thousand = note(&mut host);
        assert_eq!((host.0, host.1), (1_002 * 500_000, 1_002));
        assert!(thousand <= two, "{thousand} > {two}");
    }

    #[test]
    fn math_random_draws_the_same_on_every_load() {
        let draw = || {
            let modules = Arc::new(HashMap::new());
            let (lua, _) = state("", &modules, &[]).unwrap();
            lua.load("return math.random(1, 1000000), math.random()")
                .eval::<(i64, f64)>()
                .unwrap()
        };
        assert_eq!(draw(), draw());
    }

    #[test]
    fn begin_block_gates_gc_step_on_lua_activity() {
        let compiled = compile(
            "function onNote(e) local t = {} for i = 1, 256 do t[i] = i end _t = t end",
            &[],
            &[],
        )
        .unwrap();
        let mut machine = compiled.lua_machine();
        assert_eq!(machine.gc_steps_left, 0);
        // Idle blocks perform zero GC steps.
        for _ in 0..8 {
            machine.begin_block();
            assert_eq!(machine.gc_steps_left, 0);
        }
        // Running a callback arms the incremental GC budget, which drains back to 0 on idle.
        struct NoopHost;
        impl HostApi for NoopHost {
            fn call(&mut self, _: HostCall<'_>) -> HostValue {
                HostValue::Int(0)
            }
        }
        let co = machine.start(Callbacks::NOTE, 0).expect("note");
        let mut host = NoopHost;
        assert_eq!(machine.run(co, &mut host), Step::Done);
        assert!(machine.gc_steps_left > 0);
        let budget = machine.gc_steps_left;
        for rem in (0..budget).rev() {
            machine.begin_block();
            assert_eq!(machine.gc_steps_left, rem);
        }
        machine.begin_block();
        assert_eq!(machine.gc_steps_left, 0);
    }

    #[test]
    fn ui_run_child_timeslice_queues_yield_without_leaking_sliced_or_waiting() {
        let source = r#"
            function onNote(e)
                run(function()
                    local s = "a.b"
                    for i = 1, 450000 do
                        local x = string.sub(s, 1, string.find(s, "%.") - 1) .. tostring(i)
                    end
                    print("child_done")
                end)
                wait(25)
                print("parent_done")
            end
        "#;
        let compiled = compile(source, &[], &[]).expect("compiles");
        let mut machine = compiled.machine();
        machine.stage_widget(0, 0.0, None);
        let parent = machine.start(Callbacks::NOTE, 0).expect("start parent");

        machine.begin_block();
        let mut log = Log(Vec::new());
        // Parent called `wait(25)` after `run(f)` sliced: parent must report `Step::Wait(25_000)`,
        // NOT a leaked `Step::Yield` from the child's deadline interrupt!
        assert_eq!(machine.run(parent, &mut log), Step::Wait(25_000));

        // Spawned child must be queued with `None` (next-block slice yield), NOT `Some(0)`!
        let (child, wait_us) = machine.spawned().expect("time-sliced run() child queued");
        assert_eq!(
            wait_us, None,
            "Time-sliced run(f) child must queue (co, None), not Some(0)"
        );
        assert!(machine.spawned().is_none());

        // Child is time-sliced (`slot.waiting == false`), so `stop_wait` on child context must NOT match it,
        // while `parent` IS genuinely waiting on `wait(25)`.
        let child_ctx = machine.context(child).expect("child ctx");
        assert_eq!(
            machine.stop_wait(&|ctx| ctx == child_ctx, false),
            None,
            "Time-sliced run(f) child must have slot.waiting == false"
        );

        // Resuming `child` in the same block (budget already 0) returns `Step::Yield` without running Lua.
        let ran_before = machine.runs();
        assert_eq!(machine.run(child, &mut log), Step::Yield);
        assert_eq!(machine.runs(), ran_before);

        // Across subsequent blocks, `child` resumes cleanly in slices until `Step::Done`.
        let mut slices = 0;
        loop {
            machine.begin_block();
            let step = machine.run(child, &mut log);
            slices += 1;
            if step != Step::Yield {
                assert_eq!(step, Step::Done);
                break;
            }
        }
        assert!(slices >= 1);
        assert_eq!(machine.faults().bad_code, 0);

        // Finally resume `parent` after its 25 ms wait and confirm both finished cleanly.
        machine.begin_block();
        assert_eq!(machine.run(parent, &mut log), Step::Done);
        assert_eq!(machine.faults().bad_code, 0);
        let msgs = log.0.iter().filter(|(a, _)| *a == Action::Message).count();
        assert_eq!(msgs, 2);
    }

    #[test]
    fn lfo_batch_dedups_noop_writes_and_skips_non_engine_params() {
        let tree = "return {params={},db=0,pan=0,auxs={},layers={{params={},
            modulations={{params={Name='LFO 1',Freq='1',WaveFormType='0'},lfo={'LFO',{2,1},{3,1},{4,1}}}}}}}";
        let source = "local l = Program.layers[1].modulations['LFO 1']
            l:setParameter('Depth', 0.5)
            l:setParameter('Phase', 0.25)
            l:setParameter('Freq', 2)
            l:setParameter('Freq', 2)
            l:setParameter('Freq', 2)
            l:setParameter('Freq', 4)";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let mut m = compile(source, &modules, &[]).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).expect("start");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        let sent: Vec<_> = (log.0.iter())
            .filter(|(a, _)| *a == Action::LfoSet)
            .map(|(_, i)| (i[0], i[1], i[9]))
            .collect();
        // Only the two distinct Freq writes (2 Hz and 4 Hz) hit the 3 target groups:
        // Depth/Phase are non-engine params and repeated Freq=2 writes are deduplicated.
        assert_eq!(
            sent,
            [
                (2, 1, 2_000_000),
                (3, 1, 2_000_000),
                (4, 1, 2_000_000),
                (2, 1, 4_000_000),
                (3, 1, 4_000_000),
                (4, 1, 4_000_000),
            ]
        );
    }

    #[test]
    fn non_sustain_control_change_skips_midi_channel_host_call() {
        let source = "function onController(e) controlChange(104, 64) end";
        let mut m = compile(source, &[], &[]).unwrap().machine();
        let co = m.start(Callbacks::CONTROLLER, 0).expect("start");
        let mut log = Log(Vec::new());
        assert_eq!(finish!(m, co, &mut log), Step::Done);
        assert_eq!(m.faults().bad_code, 0);
        // Should emit SetController without ever querying MidiChannel.
        assert!(
            log.0
                .iter()
                .any(|(a, i)| *a == Action::SetController && i == &[104, 64])
        );
    }

    #[test]
    fn program_modulations_pairs_string_keys_while_index_ipairs_len_and_find_work() {
        let tree = r#"return {
            params = { Name = "Demo" },
            db = 0,
            pan = 0,
            modulations = {
                { params = { Name = "Macro 1", DisplayName = "Cutoff", Bipolar = "0", Value = "0.25" }, mod = 0 },
                { params = { Name = "Macro 2", DisplayName = "Pan", Bipolar = "1", Value = "0.5" }, mod = 1 },
            },
            layers = {},
        }"#;
        let source = r#"
            local by_pairs = {}
            for k, el in pairs(Program.modulations) do
                assert(type(k) == "string", "pairs(Program.modulations) must yield only string keys, got " .. type(k))
                if k:match("Macro") ~= nil then
                    table.insert(by_pairs, k)
                end
            end
            table.sort(by_pairs)
            assert(#by_pairs == 2 and by_pairs[1] == "Macro 1" and by_pairs[2] == "Macro 2")

            local by_ipairs = {}
            for i, el in ipairs(Program.modulations) do
                by_ipairs[i] = el:getParameter("Name")
            end
            assert(#by_ipairs == 2 and by_ipairs[1] == "Macro 1" and by_ipairs[2] == "Macro 2")

            assert(#Program.modulations == 2)
            assert(Program.modulations[1]:getParameter("Name") == "Macro 1")
            assert(Program.modulations["Macro 2"]:getParameter("DisplayName") == "Pan")
            assert(Program:findModulator("Macro 1") == Program.modulations[1])
            assert(Program:findModulator(2) == Program.modulations["Macro 2"])

            assert(Program.modulations["Macro 1"]:getParameter("Bipolar") == false)
            assert(Program.modulations["Macro 2"]:getParameter("Bipolar") == true)
        "#;
        let compiled = compile(source, &[("__program".into(), tree.into())], &[])
            .expect("UVIDemoPack modulations & Bipolar contract");
        assert!(compiled.callbacks.init);
    }

    #[test]
    fn async_updater_and_global_part_work_and_class_part_shadows_cleanly() {
        let source = r#"
            require "uvi.AsyncUpdater"
            assert(Part ~= nil and Part.program == Program and Program.parent == Part)
            local hits = 0
            local updater = AsyncUpdater(function() hits = hits + 1 end)
            assert(not updater:isUpdatePending())
            updater:trigger(10)
            updater:trigger(10)
            assert(updater:isUpdatePending())
            updater:cancel()
            assert(not updater:isUpdatePending())

            -- Augmented Orchestra defines `class 'Part'`; verify it shadows cleanly without breaking Program.parent.
            class 'Part'
            function Part:__init(x) self.x = x end
            local p = Part(42)
            assert(p.x == 42)
            assert(Program.parent:getParameter("Name") == "Part 1")

            -- VWinds `hornScript3` extends `table` with custom helpers (`function table.contains(...)`);
            -- stdlib tables must stay writable while `safeenv = true` enables Luau native codegen.
            function table.contains(t, elem)
                for i, v in ipairs(t) do
                    if v == elem then return i end
                end
                return false
            end
            assert(table.contains({10, 20, 30}, 20) == 2)
        "#;
        compile(source, &[], &[]).expect("AsyncUpdater & Part contract");

        // Monkey-patching a Luau fastcall builtin (`math.floor`) must automatically
        // disable `safeenv` so callbacks always honor the custom override.
        let patched = r#"
            local orig_floor = math.floor
            math.floor = function(x) return orig_floor(x) + 100 end
            function onNote(e)
                local v = math.floor(e.note + 0.7)
                assert(v == e.note + 100, "expected patched math.floor, got " .. tostring(v))
            end
        "#;
        let mut machine = compile(patched, &[], &[])
            .expect("patched math.floor compile")
            .machine();
        struct NoteHost;
        impl HostApi for NoteHost {
            fn call(&mut self, call: HostCall<'_>) -> HostValue {
                match call.action {
                    Action::EventId => HostValue::Int(1),
                    Action::EventNote => HostValue::Int(60),
                    Action::EventVelocity => HostValue::Int(100),
                    _ => HostValue::Int(0),
                }
            }
        }
        let co = machine.start(Callbacks::NOTE, 0).expect("start");
        assert_eq!(finish!(machine, co, &mut NoteHost), Step::Done);
        assert_eq!(
            machine.faults().bad_code,
            0,
            "{}",
            machine.faults().last_error.as_str()
        );
    }

    #[test]
    fn get_time_advances_monotonically_across_same_frame_note_callbacks() {
        struct FixedClock(f64);
        impl HostApi for FixedClock {
            fn call(&mut self, call: HostCall<'_>) -> HostValue {
                match call.action {
                    Action::EngineMs => HostValue::Real(self.0),
                    Action::EventId => HostValue::Int(1),
                    Action::EventNote => HostValue::Int(60),
                    Action::EventVelocity => HostValue::Int(100),
                    _ => HostValue::Int(0),
                }
            }
        }
        let source = r#"
            local times = {}
            local function record()
                local t1 = getTime()
                local t2 = getTime()
                assert(t1 == t2, "getTime() within one callback must stay stable")
                table.insert(times, t1)
            end
            function onNote(e) record() end
            function onRelease(e)
                record()
                if #times == 4 then
                    assert(times[1] == 50.0, "first callback gets exact ms")
                    assert(times[2] > times[1], "second same-frame note must be strictly later")
                    assert(times[3] > times[2], "same-frame release must be strictly later")
                    assert(times[4] == 60.0, "new sample frame resets to exact ms")
                end
            end
        "#;
        let mut m = compile(source, &[], &[]).unwrap().machine();
        let mut clock = FixedClock(50.0);
        for cb in [Callbacks::NOTE, Callbacks::NOTE, Callbacks::RELEASE] {
            let co = m.start(cb, 0).expect("start");
            assert_eq!(finish!(m, co, &mut clock), Step::Done);
        }
        clock.0 = 60.0;
        let co = m.start(Callbacks::RELEASE, 0).expect("start");
        assert_eq!(finish!(m, co, &mut clock), Step::Done);
        assert_eq!(m.faults().bad_code, 0, "{}", m.faults().last_error.as_str());
    }
}
