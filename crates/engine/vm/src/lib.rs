//! Script VM: bytecode, interpreter and callback coroutines (04-SCRIPT.md §2).
//!
//! Language- and format-free. A front end compiles to [`Program`]; the engine
//! implements [`HostApi`] once and drives callbacks as coroutines: `wait`
//! suspends one ([`Step::Wait`]) and the engine resumes it at the exact sample.
//! A resumed callback may be given fuel ([`Instance::set_fuel`]); otherwise there is no abort: a runaway `while` leaves at Kontakt's limit
//! and the callback continues; runtime errors are counted, never fatal.
//! Nothing allocates after [`Instance::new`].

mod action;
pub mod diagnostics;
mod execute;
mod fast;
mod fuse;
mod host;
mod machine;
pub mod midi;
mod poly;
mod program;
mod pure;
mod text;

pub use action::{Action, control, event};
pub use fuse::fuse;
pub use host::{HostApi, HostCall, HostValue};
pub use machine::{Executable, Vm};
use poly::PolyTable;
pub use program::{Bin, Cmp, Op, Program, Returns, Src};
pub use text::{TEXT_CAPACITY, Text};

/// Iterations a callback's `while` loops run between waits before Kontakt
/// leaves the loop. Counted across nested loops, so an inner loop's exit
/// does not restart a runaway outer loop's count.
pub const LOOP_LIMIT: u32 = 10_000_001;
/// Tasks a script may have parked at once besides its running callbacks.
/// UVI has no such limit: its `_Thread` list is a Lua table that grows with
/// the heap. Antartide's arpeggiator and step modulators park a run per
/// control move until its wait ends. ponytail: a fixed pool so nothing
/// allocates on the audio thread; past it a spawn is dropped and counted.
pub const TASKS: usize = 1024;
/// First iteration count at which a loop's state is compared; doubles after.
const LOOP_PROBE: u32 = 1024;

/// A front end that runs its own language (Lua) on the engine: the same
/// [`HostApi`], coroutine handles and [`Step`]s as [`Instance`].
pub trait Machine: Send {
    /// Takes a coroutine for the callback at `entry`, as [`Instance::start`].
    fn start(&mut self, entry: u32, context: u64) -> Option<CoId>;
    /// Runs it until it ends or waits, as [`Instance::run`].
    fn run(&mut self, co: CoId, host: &mut dyn HostApi) -> Step;
    fn cancel(&mut self, co: CoId);
    fn context(&self, co: CoId) -> Option<u64>;
    /// Whether a callback whose context `matches` has started and not ended
    /// (running or waiting), as [`Instance::find`] tells.
    fn is_running(&self, matches: &dyn Fn(u64) -> bool) -> bool;
    /// The current wait epoch of coroutine `co`, if live.
    fn wait_epoch(&self, _co: CoId) -> Option<u32> {
        Some(0)
    }
    /// Advances and returns the wait epoch of coroutine `co` to invalidate any
    /// previously queued resume entry.
    fn bump_wait_epoch(&mut self, co: CoId) -> Option<u32> {
        self.wait_epoch(co)
    }
    /// Ends the current wait of the callback whose context `matches`, returning
    /// its handle and updated wait epoch.
    fn stop_wait(&mut self, _matches: &dyn Fn(u64) -> bool, _rest: bool) -> Option<(CoId, u32)> {
        None
    }
    /// A task the last run started beside itself, in the order started:
    /// `None` not run yet (a front end's `spawn`), to start at the run's
    /// time after it; else run already and now waiting this many
    /// microseconds (`run`), which the host schedules like a wait.
    fn spawned(&mut self) -> Option<(CoId, Option<u64>)>;
    fn faults(&self) -> Faults;
    /// A coroutine that moves control `id` ([`Foreign::controls`]) to
    /// `value` and runs its callback, as [`Machine::start`].
    fn control(&mut self, id: i32, value: f64, context: u64) -> Option<CoId>;
    /// Whether the loaded value already includes the initial route position.
    /// Front ends without restore information keep the loaded position.
    fn control_has_route_base(&self, _id: i32) -> bool {
        true
    }
    /// A coroutine that moves control `id` from its own value's place in
    /// its range by `ratio × m` (`m` 0..=1) and runs its callback when it
    /// changes.
    fn control_mod(&mut self, _id: i32, _scale: f64, _m: f64, _context: u64) -> Option<CoId> {
        None
    }
    /// The editor moved widget `n` of the front end's own interface (one it
    /// builds itself, not from controls) to `value`: the next start of its
    /// widget entry applies it.
    fn stage_widget(&mut self, _n: u32, _value: f64, _cell: Option<u32>) {}
    /// Stages a text edit/selection for own widget `n` before the widget callback runs.
    fn stage_widget_text(&mut self, _n: u32, _text: &str) {}
    /// Widget `n` of the front end's own interface as it stands now.
    fn widget(&self, _n: u32) -> Option<WidgetLook> {
        None
    }
    /// Widget value to persist before any temporary modulation.
    fn widget_saved_value(&self, n: u32) -> Option<f64> {
        self.widget(n).map(|w| w.value)
    }
    /// Copy widget `n`'s array cells into preallocated storage.
    fn widget_cells(&self, _n: u32, _out: &mut [f64]) -> bool {
        false
    }
    /// Widget `n`'s text into `out`; false when it has none.
    fn widget_text(&self, _n: u32, _out: &mut Text) -> bool {
        false
    }
    /// The picture widget `n` shows now (its `image`, which a script swaps
    /// at run time: VWinds' seat chart) into `out`; false when it has none.
    fn widget_image(&self, _n: u32, _out: &mut Text) -> bool {
        false
    }
    /// Menu widget `n`'s item `i` (from 0) into `out`; false past its last.
    fn widget_item(&self, _n: u32, _i: u32, _out: &mut Text) -> bool {
        false
    }
    /// The state the script saves for a project, written into `out` in the
    /// front end's own form; its length, or `None` when it saves none or
    /// it does not fit.
    fn save_state(&mut self, _out: &mut [u8]) -> Option<usize> {
        None
    }
    /// The oldest file the script saved for the host to write: its path,
    /// a newline, then its contents, into `out`; its length, or `None` when
    /// there is none (or it does not fit, and it is dropped).
    fn take_file(&mut self, _out: &mut [u8]) -> Option<usize> {
        None
    }
    /// The interface the front end builds itself, as it stands now, in its
    /// own type; not real-time (the editor reads it once, after init).
    fn own_page(&self) -> Option<Box<dyn std::any::Any + Send>> {
        None
    }
    /// A block of audio begins: a machine that slices long runs gives each
    /// block one budget for all of them.
    fn begin_block(&mut self) {}
    /// How many times it ran a callback, each resume of one counted,
    /// wrapping: unchanged, its state is as it was.
    fn runs(&self) -> u32 {
        0
    }
    /// Monotonic O(1) UI revision counters `(rev, geom_rev, page_rev)` for
    /// foreign script UIs; `(0, 0, 0)` when unchanged or unsupported.
    fn ui_revisions(&self) -> (u64, u64, u64) {
        (0, 0, 0)
    }
    /// Widget `n`'s runtime geometry/order/viewport (`geom_rev` advanced);
    /// `None` when unsupported or out of range.
    fn widget_geom(&self, _n: u32) -> Option<WidgetGeom> {
        None
    }
    /// Runtime page size (`page_rev` advanced); `None` when unsupported.
    fn page_geom(&self) -> Option<PageGeom> {
        None
    }
    /// Synchronizes an external host/editor parameter change into this foreign
    /// machine's parameter state and UI watchers without echoing back to host.
    fn sync_external(&mut self, _sync: ExternalSync) {}
    /// Resets transient runtime state when the audio engine resets. Must not allocate.
    fn reset_state(&mut self) {}
}

/// An external parameter update pushed from the host editor into a foreign
/// script machine so `getParameter` and bound UI watchers stay live-synced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExternalSync {
    /// Group mix/mute/tune (`kind`: 0=Gain, 1=Pan, 2=Tune, 3=Mute).
    Group { group: usize, kind: u8, value: f64 },
    /// Bus mix/mute (`kind`: 0=Gain, 1=Pan, 2=Mute).
    Bus { bus: usize, kind: u8, value: f64 },
    /// Effect bypass (`rack`: 0=Group, 1=Bus, 2=Program, 3=Sends, 4=Main).
    EffectBypass {
        rack: u8,
        owner: usize,
        slot: u8,
        bypassed: bool,
    },
    /// Effect parameter (`param`: slot param id, `value`: physical value).
    EffectParam {
        rack: u8,
        owner: usize,
        slot: u8,
        param: u16,
        value: f64,
    },
    /// Group amplitude envelope stage (`stage`: 0=A, 1=H, 2=D, 3=S, 4=R).
    AmpEnv { group: usize, stage: u8, value: f64 },
    /// Group LFO parameter (`kind`: 0=Wave, 1=Freq, 2=Fade, 3=Phase).
    Lfo {
        group: usize,
        lfo: usize,
        kind: u8,
        value: f64,
    },
    /// Modulation route depth or bypass.
    ModRoute {
        group: usize,
        route: usize,
        is_bypass: bool,
        value: f64,
    },
}

/// What the editor redraws of a front end's own widget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidgetLook {
    pub value: f64,
    pub visible: bool,
    pub enabled: bool,
    /// A menu's item list revision: it moves when the script adds, renames
    /// or clears items.
    pub items: u32,
    /// How opaque it draws, 0 to 1: a script fades panels in and out by it.
    pub alpha: f32,
}

/// Runtime geometry, z-order, and scroll viewport of a foreign script widget,
/// copied allocation-free on the audio thread when `geom_rev` advances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidgetGeom {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub sized: [bool; 2],
    pub z: i32,
    pub viewport: Option<[i32; 2]>,
}

/// Runtime page dimensions of a foreign script UI, copied allocation-free on
/// the audio thread when `page_rev` advances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageGeom {
    pub width: f64,
    pub height: f64,
}

/// Compiled code a [`Machine`] runs; each engine makes its own machine.
pub trait Foreign: Send + Sync + std::fmt::Debug {
    /// Not real-time: builds the language state.
    fn machine(&self) -> Box<dyn Machine>;
    /// What a user can move ([`Machine::control`]), by name; its index is
    /// the control's id.
    fn controls(&self) -> &[String];
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The callback finished; its coroutine is free.
    Done,
    /// Suspended for this many microseconds; resume with [`Instance::run`].
    Wait(u64),
    /// Out of fuel ([`Instance::set_fuel`]) at a loop turn: resume it later.
    Yield,
}

/// Runtime errors, counted. Kontakt logs these and continues; so does the VM.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Faults {
    pub divide_by_zero: u64,
    pub out_of_range: u64,
    pub stack_overflow: u64,
    pub texts_cut: u64,
    pub loop_limits: u64,
    /// Callbacks not started because every coroutine was busy.
    pub no_coroutine: u64,
    /// Ill-formed bytecode (a front-end bug): the callback ended.
    pub bad_code: u64,
    /// Entry of the first callback with an observed VM event. Survives waits and nested calls.
    pub first_callback_entry: Option<u32>,
    /// The first index out of range: the array's first cell, whether it
    /// holds texts, and the index, for diagnostics.
    pub first_out_of_range: Option<(u32, bool, i32)>,
    /// Instruction that made the first invalid array access.
    pub first_out_of_range_pc: Option<u32>,
    /// Where the first division by zero was, as a code position.
    pub first_divide_by_zero: Option<u32>,
    /// What the latest script error said, with its line (a foreign machine's).
    pub last_error: FaultText,
}

/// The first error's text in a fixed buffer, so recording it on the audio
/// thread allocates nothing; a longer message is cut.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct FaultText {
    len: u8,
    // Eight rows: arrays of up to 32 derive `Default`.
    bytes: [[u8; 30]; 8],
}

impl FaultText {
    pub const CAPACITY: usize = 240;

    pub fn as_str(&self) -> &str {
        self.bytes
            .as_flattened()
            .get(..usize::from(self.len))
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or_default()
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }
}

impl std::fmt::Debug for FaultText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_str(), f)
    }
}

impl std::fmt::Write for FaultText {
    /// Appends what fits, cut at a character boundary.
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let room = Self::CAPACITY - usize::from(self.len);
        let mut take = s.len().min(room);
        while !s.is_char_boundary(take) {
            take -= 1;
        }
        let at = usize::from(self.len);
        if let (Some(to), Some(from)) = (
            self.bytes.as_flattened_mut().get_mut(at..at + take),
            s.as_bytes().get(..take),
        ) {
            to.copy_from_slice(from);
            self.len += take as u8;
        }
        Ok(())
    }
}

/// Handle of a running or suspended callback: its slot and the slot's
/// generation, so a handle kept past its callback's end finds nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoId {
    index: u16,
    generation: u16,
}

impl CoId {
    /// A handle for a [`Machine`]'s own coroutine slots.
    #[must_use]
    pub fn new(index: u16, generation: u16) -> Self {
        Self { index, generation }
    }

    #[must_use]
    pub fn index(self) -> u16 {
        self.index
    }

    #[must_use]
    pub const fn raw(self) -> u32 {
        ((self.generation as u32) << 16) | (self.index as u32)
    }

    #[must_use]
    pub fn generation(self) -> u16 {
        self.generation
    }
}

struct Coroutine {
    busy: bool,
    generation: u16,
    pc: u32,
    entry: u32,
    context: u64,
    /// Value stack: value `k` of `sp` in slot `k + 1` (see `execute`).
    stack: Box<[i64]>,
    sp: usize,
    texts: Vec<Text>,
    frames: Vec<u32>,
    /// Its note event's polyphonic cells, in [`Instance::polys`].
    poly: usize,
    loop_count: u32,
    /// Loop turns this run, whatever waits reset.
    turns: u32,
    /// Loop turns left before the run yields; 0 runs to its end or wait.
    fuel: u32,
    loop_hash: u64,
    /// A host call ran since the last stuck check: state outside the hash moved.
    hosted: bool,
    /// Counts waits and stops, so a resume queued for a stopped wait is stale.
    waits: u32,
    /// `stop_wait` with 1: every later wait passes at once.
    no_wait: bool,
    /// Suspended on a host-action wait (`wait_async`), where `pc` was rewound
    /// to re-poll the same instruction on resume.
    host_waiting: bool,
    /// Set by `stop_wait(id, 0)` while `host_waiting` so the immediate resume
    /// skips one `HostValue::Wait` and advances past `wait_async` without
    /// disabling subsequent waits in the same callback.
    skip_host_wait: bool,
}

/// One script's live state: cells, texts and its callback coroutines.
pub struct Instance {
    cells: Box<[i64]>,
    texts: Box<[Text]>,
    coroutines: Vec<Coroutine>,
    /// Bitset of busy coroutine slots (bit `i` == `coroutines[i].busy`).
    busy_mask: Box<[u64]>,
    polys: PolyTable,
    poly_defaults: Box<[i64]>,
    /// Reused host text return buffer so callbacks avoid zeroing 322 bytes on stack.
    text_out: Text,
    /// Compact 16-byte execution bytecode bound to the active [`Program`].
    fast: fast::FastCode,
    faults: Faults,
    exposed_controls: bool,
    /// Counts what may have written a cell (a run, a host's write),
    /// wrapping: unchanged, every cell is as it was.
    changes: u32,
    last_turns: u32,
    fuel: u32,
}

impl Instance {
    /// Allocates cells and `coroutines` callback slots. Not real-time.
    #[must_use]
    pub fn new(program: &Program, coroutines: usize) -> Self {
        let stack = program.max_stack.max(16);
        let text_cap = if fast::uses_text_stack(&program.code) {
            stack
        } else {
            0
        };
        let count = coroutines.max(1);
        let coroutines = (0..count)
            .map(|_| Coroutine {
                busy: false,
                generation: 0,
                pc: 0,
                entry: 0,
                context: 0,
                stack: vec![0; stack + 1].into(),
                sp: 0,
                texts: Vec::with_capacity(text_cap),
                frames: Vec::with_capacity(program.max_depth.max(1)),
                poly: usize::MAX,
                loop_count: 0,
                turns: 0,
                fuel: 0,
                loop_hash: 0,
                hosted: false,
                waits: 0,
                no_wait: false,
                host_waiting: false,
                skip_host_wait: false,
            })
            .collect();
        let polys = PolyTable::new(program.poly_cells);
        Self {
            cells: vec![0; program.cells].into(),
            texts: vec![Text::EMPTY; program.text_cells].into(),
            coroutines,
            busy_mask: vec![0u64; count.div_ceil(64)].into(),
            polys,
            poly_defaults: vec![0; program.poly_cells].into(),
            text_out: Text::EMPTY,
            fast: fast::FastCode::compile(&program.code),
            faults: Faults::default(),
            exposed_controls: false,
            changes: 0,
            last_turns: 0,
            fuel: 0,
        }
    }

    /// Whether this instance has published its controls to sibling scripts.
    #[must_use]
    pub fn exposed_controls(&self) -> bool {
        self.exposed_controls
    }

    #[must_use]
    pub fn faults(&self) -> Faults {
        self.faults
    }

    #[must_use]
    pub fn cell(&self, n: usize) -> Option<i64> {
        self.cells.get(n).copied()
    }

    pub fn set_cell(&mut self, n: usize, value: i64) {
        if let Some(c) = self.cells.get_mut(n) {
            *c = value;
            self.changes = self.changes.wrapping_add(1);
        }
    }

    pub fn set_text(&mut self, n: usize, value: Text) {
        if let Some(t) = self.texts.get_mut(n) {
            *t = value;
            self.changes = self.changes.wrapping_add(1);
        }
    }

    #[must_use]
    pub fn text(&self, n: usize) -> Option<&Text> {
        self.texts.get(n)
    }

    /// The context a callback was started with.
    #[must_use]
    pub fn context(&self, co: CoId) -> Option<u64> {
        self.coroutines
            .get(usize::from(co.index))
            .filter(|c| c.busy && c.generation == co.generation)
            .map(|c| c.context)
    }

    /// Callbacks currently running or suspended.
    #[must_use]
    pub fn busy(&self) -> usize {
        self.busy_mask.iter().map(|w| w.count_ones() as usize).sum()
    }

    #[inline]
    fn set_busy_bit(mask: &mut [u64], idx: usize) {
        if let Some(w) = mask.get_mut(idx >> 6) {
            *w |= 1u64 << (idx & 63);
        }
    }

    #[inline]
    fn clear_busy_bit(mask: &mut [u64], idx: usize) {
        if let Some(w) = mask.get_mut(idx >> 6) {
            *w &= !(1u64 << (idx & 63));
        }
    }

    /// Takes a free coroutine for a callback at `entry`. Run it with [`Instance::run`].
    pub fn start(&mut self, entry: u32, context: u64) -> Option<CoId> {
        let len = self.coroutines.len();
        let mut free_idx = None;
        for (wi, &word) in self.busy_mask.iter().enumerate() {
            if word != u64::MAX {
                let candidate = (wi << 6) + (!word).trailing_zeros() as usize;
                if candidate < len {
                    free_idx = Some(candidate);
                    break;
                }
            }
        }
        let Some(i) = free_idx else {
            self.faults.first_callback_entry.get_or_insert(entry);
            self.faults.no_coroutine += 1;
            return None;
        };
        let index = u16::try_from(i).ok()?;
        let co = self.coroutines.get_mut(i)?;
        co.poly = self.polys.take(context as u32, &self.poly_defaults);
        co.busy = true;
        Self::set_busy_bit(&mut self.busy_mask, i);
        co.generation = co.generation.wrapping_add(1);
        co.pc = entry;
        co.entry = entry;
        co.context = context;
        co.sp = 0;
        co.texts.clear();
        co.frames.clear();
        co.loop_count = 0;
        co.loop_hash = 0;
        co.hosted = false;
        co.no_wait = false;
        co.host_waiting = false;
        co.skip_host_wait = false;
        Some(CoId {
            index,
            generation: co.generation,
        })
    }

    /// Ends a suspended callback without running it further (`stop_wait` with kill).
    pub fn cancel(&mut self, co: CoId) {
        let idx = usize::from(co.index);
        if let Some(c) = self
            .coroutines
            .get_mut(idx)
            .filter(|c| c.generation == co.generation)
        {
            if c.busy {
                self.polys.free(c.poly);
                Self::clear_busy_bit(&mut self.busy_mask, idx);
            }
            c.busy = false;
        }
    }

    /// The current wait of a busy callback: a resume carrying another is stale.
    #[must_use]
    pub fn wait_epoch(&self, co: CoId) -> Option<u32> {
        self.live(co).map(|c| c.waits)
    }

    /// Advances the wait epoch of a busy callback so earlier queued resumes
    /// are dropped as stale (used when `wait_ticks` is rescheduled on tempo change).
    pub fn bump_wait_epoch(&mut self, co: CoId) -> Option<u32> {
        let c = self
            .coroutines
            .get_mut(usize::from(co.index))
            .filter(|c| c.busy && c.generation == co.generation)?;
        c.waits = c.waits.wrapping_add(1);
        Some(c.waits)
    }

    /// The busy callback whose context `matches`.
    #[must_use]
    pub fn find(&self, matches: impl Fn(u64) -> bool) -> Option<CoId> {
        for (wi, &word) in self.busy_mask.iter().enumerate() {
            let mut bits = word;
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let i = (wi << 6) + bit;
                if let Some(c) = self.coroutines.get(i)
                    && c.busy
                    && matches(c.context)
                {
                    return Some(CoId {
                        index: u16::try_from(i).ok()?,
                        generation: c.generation,
                    });
                }
            }
        }
        None
    }

    /// Ends `co`'s current wait (KSP `stop_wait`); with `rest` its later
    /// waits pass at once too. Returns the wait to resume it with.
    pub fn stop_wait(&mut self, co: CoId, rest: bool) -> Option<u32> {
        let c = self
            .coroutines
            .get_mut(usize::from(co.index))
            .filter(|c| c.busy && c.generation == co.generation)?;
        c.waits = c.waits.wrapping_add(1);
        if c.host_waiting {
            c.skip_host_wait = true;
        }
        c.no_wait |= rest;
        Some(c.waits)
    }

    fn live(&self, co: CoId) -> Option<&Coroutine> {
        self.coroutines
            .get(usize::from(co.index))
            .filter(|c| c.busy && c.generation == co.generation)
    }

    /// The next [`Instance::run`] yields after `turns` loop turns (0: never).
    pub fn set_fuel(&mut self, turns: u32) {
        self.fuel = turns;
    }

    /// Loop turns the last [`Vm::run`] made.
    #[must_use]
    pub fn last_turns(&self) -> u32 {
        self.last_turns
    }

    /// Runs a callback until it ends or waits.
    pub fn run(&mut self, program: &Program, co: CoId, host: &mut dyn HostApi) -> Step {
        if !self.fast.matches(&program.code) {
            std::hint::cold_path();
            self.fast = fast::FastCode::compile(&program.code);
        }
        let Self {
            cells,
            texts,
            coroutines,
            busy_mask,
            polys,
            poly_defaults,
            text_out,
            fast,
            faults,
            exposed_controls,
            changes,
            last_turns,
            fuel,
        } = self;
        let idx = usize::from(co.index);
        let Some(c) = coroutines
            .get_mut(idx)
            .filter(|c| c.busy && c.generation == co.generation)
        else {
            return Step::Done;
        };
        *changes = changes.wrapping_add(1);
        let poly = polys.cells_mut(c.poly);
        c.turns = 0;
        c.fuel = std::mem::take(fuel);
        let step = execute::execute(
            program,
            fast,
            cells,
            texts,
            poly,
            poly_defaults,
            text_out,
            c,
            faults,
            exposed_controls,
            host,
        );
        *last_turns = c.turns;
        if step == Step::Done {
            c.busy = false;
            Self::clear_busy_bit(busy_mask, idx);
            polys.free(c.poly);
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct WaitAsyncHost {
        still_running: bool,
        calls: usize,
    }

    impl HostApi for WaitAsyncHost {
        fn call(&mut self, call: HostCall<'_>) -> HostValue {
            if call.action == Action::WaitAsync {
                self.calls += 1;
                if self.still_running {
                    return HostValue::Wait(1000);
                }
            }
            HostValue::Nothing
        }
    }

    #[test]
    fn stop_wait_zero_cancels_wait_async_without_skipping_later_waits() {
        // Bytecode:
        //   0: Host(WaitAsync, 0, 0, Nothing)
        //   1: Push(1); Store(0)        -- proves execution passed wait_async
        //   2: Push(5000); Wait         -- subsequent wait MUST still suspend!
        //   3: Push(2); Store(0)        -- proves execution resumes after second wait
        //   4: End
        let program = Program {
            code: vec![
                Op::Host {
                    action: Action::WaitAsync,
                    ints: 0,
                    texts: 0,
                    returns: Returns::Nothing,
                },
                Op::Int(1),
                Op::Store(0),
                Op::Int(5000),
                Op::Wait,
                Op::Int(2),
                Op::Store(0),
                Op::Exit,
            ],
            cells: 1,
            text_cells: 0,
            poly_cells: 0,
            max_stack: 8,
            max_depth: 1,
            texts: Vec::new(),
        };
        let mut vm = Instance::new(&program, 4);
        let co = vm.start(0, 1).unwrap();
        let mut host = WaitAsyncHost {
            still_running: true,
            calls: 0,
        };
        // Initial run suspends on wait_async.
        assert_eq!(vm.run(&program, co, &mut host), Step::Wait(1000));
        assert_eq!(vm.cell(0), Some(0));

        // Normal poll while async is still running stays suspended.
        assert_eq!(vm.run(&program, co, &mut host), Step::Wait(1000));
        assert_eq!(vm.cell(0), Some(0));

        // stop_wait($cb_id, 0) (`rest = false`) MUST release wait_async cleanly,
        // execute cell[0] = 1, AND still pause on the subsequent `wait(5000)`.
        assert!(vm.stop_wait(co, false).is_some());
        assert_eq!(vm.run(&program, co, &mut host), Step::Wait(5000));
        assert_eq!(
            vm.cell(0),
            Some(1),
            "stop_wait(0) must advance past wait_async"
        );

        // Resuming the second wait finishes the callback cleanly.
        assert_eq!(vm.run(&program, co, &mut host), Step::Done);
        assert_eq!(vm.cell(0), Some(2));
    }

    #[test]
    fn instance_runs_more_than_64_concurrent_coroutines() {
        let program = Program {
            code: vec![Op::Int(1000), Op::Wait, Op::Exit],
            cells: 0,
            text_cells: 0,
            poly_cells: 0,
            max_stack: 4,
            max_depth: 1,
            texts: Vec::new(),
        };
        let mut vm = Instance::new(&program, 256);
        let mut host = WaitAsyncHost {
            still_running: false,
            calls: 0,
        };
        let mut cos = Vec::with_capacity(128);
        for i in 0..128u64 {
            let co = vm
                .start(0, i)
                .expect("must allocate >64 concurrent coroutines");
            assert_eq!(vm.run(&program, co, &mut host), Step::Wait(1000));
            cos.push(co);
        }
        assert_eq!(vm.busy(), 128);
        assert_eq!(vm.faults().no_coroutine, 0);
        for co in cos {
            assert_eq!(vm.run(&program, co, &mut host), Step::Done);
        }
        assert_eq!(vm.busy(), 0);
    }
}
