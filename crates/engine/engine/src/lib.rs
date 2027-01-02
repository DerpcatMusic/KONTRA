//! The audio-thread engine: one clock, one queue, one note ledger, one voice
//! pool, one render loop (02-ENGINE.md, 13-FRESH-CORE.md).
//!
//! Every event carries a sample time and takes effect at it; the loop renders
//! up to the next due item, so the host block size never changes the output
//! (rule 3). A note owns the voices it starts, and they all begin on the
//! note's sample (rule 4). Sampler behaviour (articulations, round robin,
//! crossfades, release triggers, voice groups, mic buses) is plan data the
//! engine executes, not script code. Nothing allocates after [`Engine::new`].

mod admit;
mod buses;
mod callbacks;
mod controls;
mod detect;
pub mod edit;

mod filters;
mod fx_types;
mod glide;
mod impulse_knobs;
mod inspect;
mod knobs;
mod midi;
mod midi_in;
mod midi_object;
mod modulators;
mod mono;
mod par_display;
mod param_addr;
mod params;
mod pgs;
mod racks;
mod recall;
mod refresh;
mod route_tags;
mod runtime;
mod script_files;
mod zone_commands;

mod script;
mod start;
#[cfg(feature = "trace")]
mod trace;
mod transport;
mod ui;
mod voice_gain;
mod voice_groups;
mod voice_rack;
mod zone_edits;

use std::collections::VecDeque;
use std::sync::Arc;

use kontra_ledger::{group_masks, ledger, queue, sent};

use kontra_plan as plan;

use kontra_stream::StreamClient;
use kontra_time::Frames;
use kontra_voice::{KeyUp, Scratch, Voice, VoiceStart};

pub use fx_types::{EffectRequest, Prepared};
pub use inspect::{
    BusRouteObservation, EqRouteObservation, RouteObservation, SharedEffectObservation,
    VoiceEffectObservation, VoiceObservation,
};
pub use kontra_behaviour::{
    ArpDirection, ArpStep, ArpTool, ChordMode, ChordsTool, LeapFxKey, LeapLoopSlot, LeapPerfFx,
    LeapRuntime, MAX_NKS_PAGES, MAX_NKS_SLOTS, MicrotuningTable, MidiToolKind, NksNavPage,
    NksNavSlot, NksNavState, ScalaError, ScalaMapping, ScalaScale, ToolSlot, ToolsChain,
};
pub use kontra_effects::response;
pub use kontra_effects::stem;
pub use kontra_events::{Event, HostNote, HostPattern, NoteExpression};
pub use kontra_ir as ir;
pub use kontra_plan::{
    EnginePar, EnginePars, LoopPar, NoteRelay, Recall, Saved, SavedZoneDesc, UserZone, ZoneRules,
    ZoneTable, files, midi_file, user_loops, zone_name,
};
pub use kontra_racks::MAX_SPAN as EFFECT_SPAN;
pub use kontra_racks::rack::Rack as EffectRack;
pub use kontra_script_ui::{ControlLook, Key, KeyRange, MenuItem, Page};
pub use kontra_script_ui::{ENTRY, FIRST_FONT};
pub use kontra_time::SampleTime;
pub use kontra_vm::diagnostics::{
    MAX_RUNTIME_GAP_ACTIONS, MAX_RUNTIME_GAP_PARS, ParGapKind, RuntimeGapSnapshot,
};
pub use kontra_vm::{
    Action, Executable, Faults, Foreign, Op, PageGeom, Program, Text, Vm, WidgetGeom, WidgetLook,
};
pub use kontra_voice::{Ahdsr, Envelope, Loop, Region, RenderMode, drain_retired, retired_len};
pub use ledger::NoteRef;
pub use pgs::PgsBudget;
pub use plan::{
    Atom, Bus, Control, Crossfade, Dormant, Group, GroupStart, Level, ModSync, Plan, ReleaseZones,
    Response, RoundRobin, RrCounter, SustainPedal, Trigger, Zone, ZoneIndex, compute_mod_mask,
    mod_bits,
};
pub use queue::Timed;
pub use racks::PreparedRacks;
pub use script::{
    Callbacks, CcLink, Controls, KnobModPlan, LookPars, MultiBridge, ParLaw, ParRead, ParWrite,
    ScriptPlan,
};
pub use sent::Sent;
#[cfg(feature = "trace")]
pub use trace::{RouteUnit, RouteValue, TraceEvent, VoiceEvent};
pub use transport::Play;
pub use zone_commands::detect_sample;
pub use zone_edits::{
    Edit, Purge, Unpurge, ZoneEdit, evict_group_from_plan, group_has_evicted_zones,
};

use buses::{BusState, Reroute};
use group_masks::GroupMasks;
use kontra_behaviour::Behaviour;
use ledger::{Ledger, Note, Origin, Releases};
use queue::{EventQueue, Work};
use script::{CallbackContext, CallbackFrame, Kind, Running};

use kontra_effects::MAX_SPAN;
use kontra_effects::matrix as effects;
/// Loop turns the resumed script callbacks may run in one block, a
/// millisecond or less of a heavy script. A run that reaches it yields at its next
/// loop turn and goes on at the next block, as the rest of a chain of waits
/// does: a block never holds all of a script's chunked work.
const BLOCK_SCRIPT_TURNS: u64 = 12;

/// Bit flag stored in `Note::redirect` indicating `$OUTPUT_TYPE_AUX_OUT` channel `r & 0x7F`.
pub(crate) const AUX_REDIRECT_BIT: u8 = 0x80;
/// Number of dedicated aux redirect channels (`$OUTPUT_TYPE_AUX_OUT` 0..4).
pub(crate) const AUX_CHANNELS: usize = 4;

/// Active dynamic BPM-tracking `wait_ticks` suspension.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TickWait {
    pub(crate) slot: u8,
    pub(crate) co: kontra_vm::CoId,
    pub(crate) target_ticks: f64,
    pub(crate) stopped: bool,
}

/// A voice ended early outside a voice group fades this long, a cut that never clicks.
const FADE_SECONDS: f64 = 0.010;

/// Short linear fade-out when note-length (forced 0-release) mode ends a
/// voice on note-off: instantaneous to the ear, click-free on low drums.
pub const NOTE_LENGTH_FADE_SECONDS: f64 = 0.010;

/// Counters since the engine was created. Each names a refusal or a loss.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Voices faded out because the plan's polyphony was reached.
    pub voices_stolen: u64,
    /// Voices cut without a fade: more than the voice limit were fading at once.
    pub voices_cut: u64,
    /// Note-ons refused because the note table was full.
    pub notes_refused: u64,
    /// Events refused because the queue was full.
    pub events_refused: u64,
    /// Script resumes put off to the next frame: one frame already ran as
    /// many as the queue holds.
    pub resumes_deferred: u64,
    /// Source frames voices played as silence because data was late.
    pub missing_frames: u64,
    /// Script actions this engine does not implement yet (they returned 0).
    pub actions_unhandled: u64,
    /// Script `message` calls.
    pub messages: u64,
    /// Script callbacks started, and waits resumed.
    pub script_starts: u64,
    pub script_resumes: u64,
    /// Failed callback starts can change VM faults without running any instructions.
    pub script_start_failures: u64,
    /// Script loop turns run, a measure of the work a script did.
    pub script_turns: u64,
    /// Controllers (and aftertouch) a script kept from the instrument, and
    /// those it kept and set its own value for instead.
    pub controllers_ignored: u64,
    pub controllers_replaced: u64,
}

struct Slot {
    voice: Voice,
    /// The owner. `None` only while the voice is idle.
    note: Option<NoteRef>,
    zone: usize,
    started: SampleTime,
    /// Extra gain fixed at start (release-trigger decay).
    factor: f32,
    /// Its group's inserts that run on this voice alone.
    rack: Vec<voice_rack::Unit>,
    /// The delay lines its combs run on, sized at build.
    comb_lines: Vec<[f32; 2]>,
    /// Its lagging pitch routes' semitones, each where it is and where it
    /// goes ([`voice_gain::Bend`]).
    bend: [[f32; 2]; kontra_voice::LAGS],
    /// Its group's pan, gliding the same way.
    pan: [f32; 2],
    /// Cycles its LFOs' live rate routes added ([`modulators::Age::warp`]),
    /// one per LFO of the group with the most (chaos too; stretch: one per
    /// envelope of the group with the most).
    warp: Box<[f32]>,
    /// Phase offsets in cycles latched at note-on ([`modulators::Age::lfo_phase`]).
    lfo_phase: Box<[f32]>,
    /// Its chaotic LFOs' states ([`modulators::Chaos`]).
    chaos: Box<[modulators::Chaos]>,
    /// Its envelopes' stage stretches ([`modulators::Age::stretch`]).
    stretch: Box<[modulators::EnvScale]>,
    /// Unmodulated amplitude release at voice start.
    release_base: u32,
    /// Its portamento, while it slides ([`glide::Slide`]).
    slide: Option<glide::Slide>,
    /// Starting sample frame (or reverse distance from zone end) for zone envelopes.
    start_frame: f64,
    /// Per-voice envelope followers (polyphonic tracking, zero RT allocation).
    followers: Box<[kontra_dsp::dynamics::EnvelopeFollower]>,
    /// Cached per-voice envelope follower output levels (`0..=1`).
    follower_vals: Box<[f32]>,
    /// Cached `(semitones, rate_ratio, base_step)` to skip `exp2_f64` when pitch is unchanged.
    base_step_cache: (f64, f64, f64),
    #[cfg(feature = "trace")]
    pending_trace_cc: std::cell::Cell<u128>,
}

pub struct Engine {
    #[cfg(feature = "trace")]
    trace: Option<trace::Trace>,
    now: SampleTime,
    rate: u32,
    /// Host tempo, quarter notes per minute (tempo-synced LFOs).
    tempo: f32,
    mouse_event_type: u8,
    transport: transport::Transport,
    /// Script modulation values sent to every event, read by notes not sent
    /// their own; while one ramps (until `ramping_until`) voices re-read routes.
    script_mods: Box<[Option<(u16, ledger::Ramp)>]>,
    ramping_until: u64,
    plan: Arc<Plan>,
    /// Responses scripts loaded while loading (`load_ir_sample`): name,
    /// how prepared, the response. Convolution indices past the plan's.
    loaded: Vec<(String, ir::Impulse, Response)>,
    /// Each convolution slot's last asked-for response (impulse_knobs.rs).
    wanted: Vec<impulse_knobs::Wanted>,
    /// Effects scripts asked to load since the host last drained them.
    requests: Vec<fx_types::EffectRequest>,
    staged_fx: Vec<fx_types::StagedFx>,
    bus_outputs: Box<[Option<u8>]>,
    /// Bumped on every [`Self::recall`] so stale in-flight effect/response loads are rejected.
    recall_epoch: u64,
    /// Controllers the scripts' controls set ([`Self::sent_controllers`]).
    sent: Sent,
    /// `set_zone_par` calls waiting for the host (zone_edits.rs).
    zone_edits: Vec<ZoneEdit>,
    /// `purge_group(g, 1)` of dormant groups waiting for the host (zone_edits.rs).
    unpurges: Vec<Unpurge>,
    /// Per-group O(1) membership bitset for `unpurges` (zero RT allocs).
    unpurge_queued: Box<[bool]>,
    purges: Vec<Purge>,
    group_evicted: Box<[bool]>,
    /// Per script slot, the edits refused because that queue was full.
    zone_refused: Box<[u32]>,
    /// The block being rendered ends here; script turns run before it began.
    block_end: SampleTime,
    /// Loop turns resumed callbacks have run this block.
    block_turns: u64,
    /// Loop turns the next resumed script run may take before it yields.
    fuel: u32,
    /// Whether the plan has zones that play on release (a scan of every zone,
    /// so kept, not asked each block).
    release_zones: bool,
    /// Whether any zone in the plan has `repeat_cuts == true`.
    has_repeat_cuts: bool,
    /// Whether any group has `SIDECHAIN` modulation routes.
    has_sidechain_mods: bool,
    /// Whether any plan bus statically targets `BYPASS_INSERTS` or `DIRECT_MAIN`.
    has_plan_special_bus: bool,
    /// Whether any active insert/main/bus/group slot holds a dynamics meter target.
    has_fx_meters: bool,
    /// The host keys held down (bit = key) as of this ledger version.
    keys_down: (u64, u128),
    /// Each zone's key range, packed: a note's start scans these, not the zones.
    zone_index: Arc<plan::ZoneIndex>,
    /// A zone edit landed in the plan at once, not yet in `zone_index`.
    zones_edited: bool,
    /// When `true`, every note stops at note-off over [`NOTE_LENGTH_FADE_SECONDS`]
    /// (overriding one-shot, long envelope releases, and release triggers).
    note_length: bool,
    stream: StreamClient,
    queue: EventQueue,
    notes: Ledger,
    behaviour: Behaviour,
    voices: Vec<Slot>,
    slot_queues: admit::Queues,
    group_slots: refresh::GroupSlots,
    /// One past the last slot that may be playing: slots start lowest free
    /// first, so the per-span loops stop here (`render_span` lowers it).
    live_end: usize,
    /// The buffers every voice renders through, in turn.
    voice_scratch: Scratch,
    buses: Vec<BusState>,
    /// Sustain pedal down (logical hold state), per port and channel.
    pedal: [bool; kontra_behaviour::CHANNELS],
    /// Raw physical CC #64 >= 64 state per port and channel (for edge-triggered Hold toggle).
    pedal_raw: [bool; kontra_behaviour::CHANNELS],
    /// Sostenuto pedal (CC 66) down, per port and channel.
    sostenuto: [bool; kontra_behaviour::CHANNELS],
    /// Scratch for ledger queries, capacity = note table size.
    hits: Vec<NoteRef>,
    admission: Box<[admit::Mark]>,
    mark_epoch: u32,
    ended: Vec<HostNote>,
    stats: Stats,
    /// Each script slot's state; taken out while its callback runs.
    vms: Box<[Option<kontra_vm::Vm>]>,
    /// Per script slot bypass state toggled from the editor.
    script_bypassed: Box<[bool]>,
    /// Typed callback context per active coroutine slot, preserved across `wait(...)`.
    co_frames: Box<[Box<[Option<CallbackFrame>]>]>,
    /// Consecutive sub-span `wait(micros)` count per coroutine slot to detect
    /// polling spin-loops and coalesce their wakeups to the control-rate grid.
    co_wait_streak: Box<[Box<[u32]>]>,
    /// True while draining queued events at the current sample in `process_multi_inner`.
    in_dispatch: bool,
    /// Pending full voice refresh coalesced until the end of the current dispatch burst.
    deferred_refresh_all: bool,
    /// Pending per-CC voice refreshes (bitmask for CC 0..128) coalesced across dispatch.
    deferred_refresh_cc: u128,
    /// Pending per-channel CC voice refreshes coalesced across one dispatch timestamp.
    deferred_ch_dirty: u64,
    deferred_ch_cc: [u128; kontra_behaviour::CHANNELS],
    running: Running,
    /// Notes through every script slot, starting once the callback returns.
    pending: Vec<NoteRef>,
    /// Script controls a script's `set_controller` moved through their MIDI
    /// links (slot, UI id, value), drained FIFO once the callback turn finishes.
    linked: VecDeque<(u8, i32, i64)>,
    /// Notes a callback played, still to pass the slots after it.
    forward: Vec<NoteRef>,
    pgs: pgs::Pgs,
    /// Each script slot's listener timer.
    /// Per script slot: the millisecond and beat timers.
    timers: Box<[callbacks::Timers]>,
    /// `stop_wait` calls not yet applied: (slot, callback id, skip later waits).
    stop_waits: Vec<(u8, u32, bool)>,
    masks: GroupMasks,
    /// Fallback group-mask row for non-note callbacks without a coroutine slot.
    cb_mask_slot: usize,
    /// Starting row in `masks` for each script slot's per-coroutine non-note group masks,
    /// so concurrent waiting non-note callbacks keep independent group masks across `wait()`.
    co_mask_base: Box<[usize]>,
    /// Per-group selection state for `%GROUPS_SELECTED` (all selected by default).
    selected_groups: Box<[bool]>,
    /// Scratch for script event targets (an action may run inside a ledger query).
    targets_scratch: Vec<NoteRef>,
    /// A voice's next warps while its current ones are read (one per LFO,
    /// as [`Slot::warp`]), and its envelopes' stretches while they are
    /// worked out at note-on and note-off (as [`Slot::stretch`]).
    warp_scratch: Box<[f32]>,
    /// Per-group values `refresh_timed` computes once per span.
    group_span: modulators::GroupSpanCache,
    /// Per-group shared voice-EQ tuning cache for the current span/refresh pass.
    eq_span: voice_rack::EqSpanCache,
    lfo_phase_scratch: Box<[f32]>,
    stretch_scratch: Box<[modulators::EnvScale]>,
    /// Notes a running callback changed; their voices refresh when it ends.
    refresh_later: Vec<NoteRef>,
    /// Latest controller values per port and MIDI channel (64 channels × 130 entries),
    /// as scripts read them (`%CC`).
    cc_values: Box<[[u8; 130]; kontra_behaviour::CHANNELS]>,
    /// Which address a data entry LSB answers per port and MIDI channel:
    /// RPN (`false`) or NRPN (`true`), whichever pair arrived last; none before one did.
    rpn_nrpn: [Option<bool>; kontra_behaviour::CHANNELS],
    /// Monotonic MIDI-queue event id (`1..=0xFFFF`, disjoint from `NoteRef` ids)
    /// assigned to each incoming `on midi_in` message.
    next_midi_id: u16,
    /// Each key's last polyphonic aftertouch (`%POLY_AT`).
    poly_at: [u8; 128],
    /// Each key's most recent host attack velocity (`1..=127`, 0 before first hit).
    last_key_velocity: [u8; 128],
    /// Re-entrancy guard preventing relay-to-relay chaining.
    in_relay: bool,
    /// When set, the in-flight CC relay only starts groups bound to `(cc, low, high)`.
    relay_cc: Option<(u8, u8, u8)>,
    /// Time Machine Pro voice limits: standard, high quality.
    voice_limits: [i32; 2],
    /// Whether `set_voice_limit` was explicitly called for standard / HQ mode.
    voice_limit_set: [bool; 2],
    /// What `set_midi` made in the running `on midi_in`: count and messages.
    midi_made: (usize, [[u8; 4]; midi_in::MADE]),
    /// Where `$KSP_TIMER` counts from (`reset_ksp_timer`).
    timer_at: SampleTime,
    last_message: Text,
    /// What a recall of saved values does to the scripts.
    recall: Recall,
    /// The values recalled last, by slot (`read_persistent_var` reads them).
    recalled: Box<[Saved]>,
    /// True while `new` runs the scripts' `init`, off the audio thread.
    building: bool,
    /// While `on init` runs at load, the cells `read_persistent_var`
    /// reloaded, by slot (texts flagged): the end-of-init restore skips them.
    reloaded: Vec<(u8, std::ops::Range<u32>, bool)>,
    /// The MIDI object (`mf_*`).
    midi: midi_object::Object,
    /// Array files scripts asked to load or save, for the control side.
    files: Vec<kontra_plan::files::FileRequest>,
    /// The editor's answers to picks (`PickFile`): slot, async id, and the
    /// file name, none when cancelled; until the script reads them.
    picked: Vec<(u8, i32, Option<kontra_vm::Text>)>,
    diagnostics: kontra_vm::diagnostics::HostDiagnostics,
    memo: modulators::Memo,
    evaluation: voice_gain::Evaluation,
    /// The instrument's level, pan and tune (a script's group -1); level and
    /// pan move [`Self::output`], after every effect.
    instrument: Level,
    /// The expression controller's share of the output gain.
    expression: f32,
    /// How the output's pan turns the far channel down.
    balance: ir::Balance,
    output: kontra_dsp::core::Fader,
    /// The instrument insert rack, on the final mix.
    rack: racks::Rack,
    /// Reads the routes onto script knobs ([`kontra_plan::KnobModPlan`]).
    knobs: racks::Rack,
    /// The loaded and last [scale, add] sums for each routed knob.
    knob_reads: Box<[[[f32; 2]; 2]]>,
    /// Dense destination for each route, with targets in first occurrence order.
    knob_targets: Box<[usize]>,
    knob_sums: Box<[(u8, i32, [f32; 2])]>,
    knob_moved_scratch: Vec<(u8, i32, f64, f64)>,
    /// One single-slot rack per send slot, its input, then the main rack.
    sends: Box<[racks::Rack]>,
    taps: Box<[Box<[[f32; 2]]>]>,
    main: racks::Rack,
    ids: callbacks::Ids,
    /// Seconds since the Unix epoch when the engine was made: the clock
    /// `$NI_DATE_*` and `$NI_TIME_*` read, advanced by the frames rendered.
    // ponytail: UTC, read once off the audio thread; local time needs the host's offset.
    wall_start: i64,
    ui: kontra_script_ui::Store,
    /// The picture names scripts asked a font id for, by script slot, in
    /// the order asked.
    /// The plan's groups as scripts have changed them.
    groups: Box<[Group]>,
    /// True if any group has at least one envelope follower.
    has_followers: bool,
    /// Pre-allocated scratch buffer for tapping voice audio into per-voice followers.
    follower_scratch: Box<[[f32; 2]]>,
    /// Pre-allocated scratch buffer for groups routed directly past the instrument insert rack.
    direct_bypass_mix: Box<[[f32; 2]]>,
    /// Active frame length written into `direct_bypass_mix` this span.
    direct_bypass_dirty: usize,
    /// Pre-allocated scratch buffers for groups routed directly to output stems `1..16`.
    direct_stem_mix: Box<[Box<[[f32; 2]]>]>,
    /// Active frame length written into each `direct_stem_mix` lane this span.
    direct_stem_dirty: Box<[usize]>,
    /// True if any group uses direct output routing.
    has_direct_out: bool,
    /// Pre-allocated 8-voice scratch buffers for SIMD FX batching (zero RT stack memset).
    lp_batch_bufs: Vec<[[f32; 2]; MAX_SPAN as usize]>,
    /// Pre-allocated 8-voice per-frame amp gain scratch buffers for `PreAmpExact` batching.
    lp_amp_bufs: Vec<[[f32; 2]; MAX_SPAN as usize]>,
    /// Reusable SIMD voice batch buckets (avoids zeroing ~1.6 KB on the stack every span).
    batch_buckets: filters::BatchBuckets,
    /// Pre-allocated per-worker voice scratch and bus/chain/group accumulation buffers for `RtPool`.
    voice_pool_scratch: racks::pool::VoicePoolScratch,
    /// Each portamento scope's latest note ([`glide`]).
    glides: [glide::Latest; glide::SCOPES],
    /// The last two notes to arrive (played keys and script notes) and their keys, newest first
    /// ([`ir::Glide::from_heard`]).
    heard: [Option<(NoteRef, u8)>; 2],
    /// Each mono voice group's line ([`mono`]), by voice group.
    lines: Box<[mono::Line]>,
    /// While set, notes start only their zones in this voice group (a
    /// line's older key coming back).
    only_voice_group: Option<u32>,
    /// The plan's voice groups as scripts left them (`set_voice_line`).
    voice_groups: Box<[ir::VoiceGroup]>,
    /// A stamp per ledger slot: the notes a note-counting voice group
    /// has seen in its current count (voice_groups.rs). Sized at build.
    note_seen: Box<[u32]>,
    note_stamp: u32,
    /// Precompiled per-group modulation bitmasks and dense target buckets.
    mod_index: Box<[kontra_plan::modulation::GroupModIndex]>,
    /// The routes each script `#key` tag names.
    route_tags: route_tags::RouteTags,
    /// The group whose route amounts the running callback moved, and whether
    /// others too: its voices refresh once, when it returns or waits.
    routes_moved: Option<(usize, bool)>,
    /// Shared EQ chains, and each group's chain (a zone plays through its
    /// group's, so `set_zone_par` moving it needs no rebuild).
    chains: Vec<filters::Chain>,
    group_chain: Box<[Option<u16>]>,
    /// Per group on a shared chain, the private chain it takes once a write
    /// moves its inserts (filters.rs).
    group_private: Box<[Option<u16>]>,
    /// Per group, whether its inserts were written since the last span.
    group_moved: Box<[bool]>,
    /// Pre-allocated list of groups marked dirty in `group_moved` (O(1) `follow_groups`).
    moved_groups: Vec<usize>,
    /// CSR offsets (`len == groups.len() + 1`) into `group_owned_chains`.
    group_owned_off: Box<[u32]>,
    /// Chain indices owned by each group (`c.owner() == Some(g)`).
    group_owned_chains: Box<[u16]>,
    /// Pre-allocated active/awake chain indices for O(awake) `mix_chains`.
    awake_chains: Vec<usize>,
    /// Per-chain O(1) membership flag for `awake_chains`.
    chain_awake: Box<[bool]>,
    groups_moved: bool,
    /// Pre-indexed `(group, hash(mod_name)) -> slot` table for `FindMod`.
    mod_name_index: kontra_behaviour::mod_pars::ModNameIndex,
    /// Per group, the inserts that run on each voice.
    voice_units: Box<[Arc<[voice_rack::Unit]>]>,
    /// Per group, the first slot its summed voices run (group_racks.rs).
    group_split: Box<[Option<usize>]>,
    /// One voice's audio on its way through its filter.
    scratch: Box<[[f32; 2]]>,
    /// The compiled [`ir::AudioGraph`] every span routes through: the plan's
    /// own, or its buses lowered ([`kontra_racks::graph::lower`]).
    graph: kontra_racks::graph::GraphRuntime,
    /// Validation/compilation error captured if `plan.graph` failed to compile (e.g. a cycle).
    graph_error: Option<String>,
    /// A bus moving to another stem, or the graph the last move replaced.
    reroute: Option<Box<Reroute>>,
    /// Per-group stereo sum buffers feeding [`Self::graph`]'s group inputs
    /// (empty when it has none).
    group_mix: Box<[Box<[[f32; 2]]>]>,
    /// Per-group high-water dirty length for `group_mix` (0 = guaranteed zero).
    group_mix_dirty_len: Box<[usize]>,
    /// Pre-allocated list of group indices written in the current span.
    dirty_groups: Vec<usize>,
    /// Per-bus high-water dirty length for `buses[b].mix` (0 = guaranteed zero).
    bus_dirty_len: Box<[usize]>,
    /// Pre-allocated list of bus indices written in the current span.
    dirty_buses: Vec<usize>,
    /// True during a span when any voice redirected its output to a bus in graph mode.
    graph_redirected: bool,
    /// When enabled, `process_multi` accumulates per-stage timings into `stage_ns`.
    stage_timing: bool,
    /// Per-block stage timings in nanoseconds:
    /// `[0]` Script/Events, `[1]` Mod/Control, `[2]` Voice Render,
    /// `[3]` Voice Filters, `[4]` Groups/Chains, `[5]` Bus/Master FX.
    pub stage_ns: [u64; 6],
    /// Opt-in inclusive timers for VM, zone starts, limits, slot search and rack setup.
    pub dispatch_ns: Option<[u64; 5]>,
    /// Global key root (`0..12`, `set_global_key`) and scale index (`set_global_scale`).
    global_key: u8,
    global_scale: i32,
    /// Registered async subscriptions (`subscribe_async(id, group, flag)`), preallocated.
    async_subs: Vec<(i32, i32, i32)>,
    /// Live per-group voice-group overrides (`None` = use zone default).
    group_voice_group: Box<[Option<i32>]>,
    /// Optional per-script MIDI channel gates (`None` = omni, `Some(ch)` = 0..63).
    script_channels: [Option<u8>; 16],
    /// Dedicated aux redirect buffers (`$OUTPUT_TYPE_AUX_OUT` 0..AUX_CHANNELS).
    aux_mix: [Box<[[f32; 2]]>; AUX_CHANNELS],
    /// Per-aux dirty frame length for the current span.
    aux_dirty: [usize; AUX_CHANNELS],
    /// Per-aux peak levels since last `take_aux_peak`.
    aux_peaks: [[f32; 2]; AUX_CHANNELS],
    /// Monotonic elapsed ticks at live BPM (960 PPQ), driving dynamic `wait_ticks`.
    tick_pos: f64,
    /// Active `wait_ticks` coroutines rescheduled dynamically on BPM changes.
    tick_waits: Vec<TickWait>,
    /// Currently executing coroutine ID inside `step_script`.
    running_co: Option<kontra_vm::CoId>,
    /// Multi-script `set_engine_par_m` writes issued before a `MultiBridge` is attached
    /// (e.g. during `on init`), drained into the rack bridge on the first process block.
    pending_multi_pars: Vec<(u8, EnginePar, i32, i32, i32, i32)>,
    /// Consolidated auxiliary state (group start criteria, aux levels, control bindings, flags).
    pub(crate) extras: kontra_behaviour::ScriptExtras,
    /// Monotonic and legato voice step counters for deterministic `Source::VoiceStep`.
    pub(crate) voice_ordinal: u32,
    pub(crate) legato_ordinal: u32,
}

impl Engine {
    /// Allocates every pool the plan asks for, plus spare slots so stolen voices fade. Not real-time.
    #[must_use]
    pub fn new(plan: Arc<Plan>, stream: StreamClient, rate: u32) -> Self {
        Self::new_inner(plan, stream, rate, None)
    }
    /// Like [`Self::new`], returning any graph compilation error.
    pub fn try_new(plan: Arc<Plan>, stream: StreamClient, rate: u32) -> Result<Self, String> {
        let mut engine = Self::new_inner(plan, stream, rate, None);
        engine.graph_error.take().map_or(Ok(engine), Err)
    }
    /// Graph compilation error if `plan.graph` could not be compiled.
    #[must_use]
    pub fn graph_error(&self) -> Option<&str> {
        self.graph_error.as_deref()
    }
    /// Current global musical key root (`0..12`, C=0..B=11) set by `set_global_key`.
    #[must_use]
    pub fn global_key(&self) -> u8 {
        self.global_key
    }
    /// Current global scale index set by `set_global_scale`.
    #[must_use]
    pub fn global_scale(&self) -> i32 {
        self.global_scale
    }
    /// Auxiliary script/runtime state (flags, watch log, control bindings, selected zones).
    #[must_use]
    pub fn extras(&self) -> &kontra_behaviour::ScriptExtras {
        &self.extras
    }
    /// Mutable auxiliary script/runtime state.
    pub fn extras_mut(&mut self) -> &mut kontra_behaviour::ScriptExtras {
        &mut self.extras
    }
    /// Live NKS2 navigation state (pages, banks, slots).
    #[must_use]
    pub fn nks_nav(&self) -> &NksNavState {
        &self.extras.nks_nav
    }
    /// Mutable NKS2 navigation state (for hardware page stepping).
    pub fn nks_nav_mut(&mut self) -> &mut NksNavState {
        &mut self.extras.nks_nav
    }
    /// Last `.kscript` / Komplete UI path requested via `load_komplete_ui`, if non-empty.
    #[must_use]
    pub fn komplete_ui_request(&self) -> Option<&str> {
        let s = self.extras.komplete_ui_request.as_str();
        (!s.is_empty()).then_some(s)
    }
    /// Monotonic counter incremented on every `load_komplete_ui` call.
    #[must_use]
    pub fn komplete_ui_generation(&self) -> u32 {
        self.extras.komplete_ui_generation
    }
    /// Last Native UI entry path requested via `load_native_ui`, if non-empty.
    #[must_use]
    pub fn native_ui_request(&self) -> Option<&str> {
        let s = self.extras.native_ui_request.as_str();
        (!s.is_empty()).then_some(s)
    }
    /// Monotonic counter incremented on every `load_native_ui` call.
    #[must_use]
    pub fn native_ui_generation(&self) -> u32 {
        self.extras.native_ui_generation
    }
    /// Installs a compiled Scala `.scl`/`.kbm` microtuning table (zero audio-thread alloc).
    pub fn set_microtuning(&mut self, table: MicrotuningTable) {
        self.extras.microtuning = table;
    }
    /// Resets microtuning back to standard 12-TET (A4 = 440 Hz).
    pub fn clear_microtuning(&mut self) {
        self.extras.microtuning.clear();
    }
    /// Active microtuning table.
    #[must_use]
    pub fn microtuning(&self) -> &MicrotuningTable {
        &self.extras.microtuning
    }
    /// Applies 5-limit Just Intonation anchored to the current `global_key` (`set_global_key`).
    pub fn apply_global_scale_just_intonation(&mut self) {
        let a4 = f64::from(self.extras.microtuning.reference_a4_hz).max(1.0);
        self.extras.microtuning = MicrotuningTable::just_intonation_for_key(self.global_key, a4);
    }
    /// MIDI Tools chain (Chords, Phrases/Arp, Transpose/Quantize).
    #[must_use]
    pub fn tools_chain(&self) -> &ToolsChain {
        &self.extras.tools_chain
    }
    /// Mutable MIDI Tools chain.
    pub fn tools_chain_mut(&mut self) -> &mut ToolsChain {
        &mut self.extras.tools_chain
    }
    /// Leap (`.nkl`) loop-kit & performance FX runtime.
    #[must_use]
    pub fn leap(&self) -> &LeapRuntime {
        &self.extras.leap
    }
    /// Mutable Leap runtime.
    pub fn leap_mut(&mut self) -> &mut LeapRuntime {
        &mut self.extras.leap
    }
    /// Completes an async subscription matching `id` with string `payload`.
    pub fn dispatch_async_subscription(&mut self, id: i32, payload: &str) -> bool {
        let Some(&(_, sub_slot, _)) = self
            .async_subs
            .iter()
            .find(|s| s.2 != 0 && (s.0 == id || s.0 <= 0))
        else {
            return false;
        };
        self.extras.async_str_value.set(payload);
        let slot = u8::try_from(sub_slot.max(0)).unwrap_or(0);
        self.async_complete(slot, id, crate::queue::Exit::Done);
        true
    }
    /// Marks `group` selected/unselected for `%GROUPS_SELECTED`.
    pub fn set_group_selected(&mut self, group: usize, selected: bool) {
        if let Some(slot) = self.selected_groups.get_mut(group) {
            *slot = selected;
        }
    }
    /// Whether `group` is selected (`%GROUPS_SELECTED[group]`).
    #[must_use]
    pub fn is_group_selected(&self, group: i32) -> bool {
        usize::try_from(group)
            .ok()
            .and_then(|g| self.selected_groups.get(g).copied())
            .unwrap_or(false)
    }
    /// Peak stereo level on aux redirect channel `aux` since the last call, then resets.
    pub fn take_aux_peak(&mut self, aux: usize) -> [f32; 2] {
        self.aux_peaks.get_mut(aux).map_or([0.0; 2], std::mem::take)
    }
    /// Flushes any `set_engine_par_m` mutations queued during `on init` into `bridge`.
    pub fn drain_multi_pars(&mut self, bridge: &mut dyn MultiBridge) {
        for i in 0..self.pending_multi_pars.len() {
            if let Some(&(src_slot, par, value, slot, generic, target)) =
                self.pending_multi_pars.get(i)
            {
                let script = self.plan.scripts.get(usize::from(src_slot));
                let _ = bridge.set_engine_par_m(script, par, value, slot, generic, target);
            }
        }
        self.pending_multi_pars.clear();
    }
    /// Restricts script `slot` to MIDI channel `channel` (`None` = omni).
    pub fn set_script_channel(&mut self, slot: u8, channel: Option<u8>) {
        if let Some(c) = self.script_channels.get_mut(usize::from(slot)) {
            *c = channel.map(|ch| ch.min(63));
        }
    }
    /// Configured MIDI channel gate for script `slot` (`None` = omni).
    #[must_use]
    pub fn script_channel(&self, slot: u8) -> Option<u8> {
        self.script_channels
            .get(usize::from(slot))
            .copied()
            .flatten()
    }
    #[inline]
    pub(crate) fn script_allows_channel(&self, slot: u8, channel: u8) -> bool {
        self.script_channel(slot).is_none_or(|c| c == channel)
    }
    #[inline]
    pub(crate) fn zone_voice_group(&self, zone: &Zone) -> Option<u32> {
        self.group_voice_group
            .get(zone.group as usize)
            .copied()
            .flatten()
            .map_or(zone.voice_group, |v| u32::try_from(v).ok())
    }
    /// Create an engine with bounded tracing enabled before its init callbacks.
    #[cfg(feature = "trace")]
    #[must_use]
    pub fn new_traced(plan: Arc<Plan>, stream: StreamClient, rate: u32, capacity: usize) -> Self {
        Self::new_inner(plan, stream, rate, Some(capacity))
    }

    fn new_inner(
        plan: Arc<Plan>,
        stream: StreamClient,
        rate: u32,
        _trace_capacity: Option<usize>,
    ) -> Self {
        // Standalone callers use the global fallback. First access reads
        // the environment and may start threads, so do it before playback.
        let _ = racks::pool::RtPool::global();
        kontra_behaviour::source_mode::prepare_interpolation();
        let out = plan.output;
        let mut shared: Box<[Group]> = plan.groups.clone().into();
        // Pre-reserve envelope breakpoints (max 31 stages) and stepped tables
        // (max 32 steps + sentinel) at engine construction so live script edits
        // never allocate on the audio thread.
        for g in &mut shared {
            g.refresh_mod_mask();
            for e in &mut g.envelopes {
                if e.points.capacity() < 32 {
                    e.points.reserve(32 - e.points.len());
                }
            }
            for s in &mut g.shapers {
                if s.stepped && s.table.capacity() < 33 {
                    s.table.reserve(33 - s.table.len());
                }
            }
        }
        let voice_groups: Box<[ir::VoiceGroup]> = plan.voice_groups.clone().into();
        let rack = racks::Rack::new(&plan.inserts, rate, &[]);
        let sends: Box<[racks::Rack]> = plan
            .sends
            .iter()
            .map(|slot| racks::Rack::new(std::slice::from_ref(slot), rate, &[]))
            .collect();
        let stereo_span = || kontra_dsp::core::delay::zeroed_ring::<[f32; 2]>(MAX_SPAN as usize);
        let taps = (0..sends.len()).map(|_| stereo_span()).collect();
        let main = racks::Rack::new(&plan.main, rate, &[]);
        let knobs = racks::Rack::reader(&plan.knob_blends, &plan.knob_lfos, rate);
        let mut indices = std::collections::HashMap::new();
        let mut sums = Vec::new();
        let knob_targets = plan
            .knob_mods
            .iter()
            .map(|k| {
                *indices.entry((k.slot, k.id)).or_insert_with(|| {
                    let i = sums.len();
                    sums.push((k.slot, k.id, [0.0; 2]));
                    i
                })
            })
            .collect();
        let knob_reads = vec![[[0.0; 2]; 2]; sums.len()].into();
        let knob_moved_scratch = Vec::with_capacity(sums.len());
        let knob_sums = sums.into_boxed_slice();
        // A voice that ends early (stolen, choked or faded by a script)
        // fades for FADE_SECONDS in a spare slot. A chord on a full pool
        // steals one voice per note at once, up to the whole limit, so with
        // a spare per voice no fade is cut short (a click) unless more than
        // the limit are fading at once (tests/playability.rs).
        let pool = 2 * plan.voices + 1;
        let lfos = plan.groups.iter().map(|g| g.lfos.len()).max().unwrap_or(0);
        let envelopes = plan.groups.iter().map(|g| g.envelopes.len());
        let envelopes = envelopes.max().unwrap_or(0);
        let max_followers = plan
            .groups
            .iter()
            .map(|g| g.followers.len())
            .max()
            .unwrap_or(0);
        let default_ef = kontra_dsp::dynamics::EnvelopeFollowerSettings {
            attack_ms: 10.0,
            release_ms: 100.0,
            adaption_ms: 0.0,
            gain_db: 0.0,
        };
        let mod_name_index = kontra_behaviour::mod_pars::build_mod_name_index(&plan.groups);
        let voices = (0..pool)
            .map(|_| {
                let mut voice =
                    Voice::allocate_with_granular(plan.groups.iter().any(|g| g.granular.is_some()));
                voice.set_sample_rate(rate);
                let followers = (0..max_followers)
                    .map(|_| kontra_dsp::dynamics::EnvelopeFollower::new(default_ef, rate.max(1)))
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                Slot {
                    voice,
                    note: None,
                    zone: 0,
                    started: SampleTime(0),
                    factor: 1.0,
                    rack: Vec::new(),
                    comb_lines: Vec::new(),
                    bend: [[0.0; 2]; kontra_voice::LAGS],
                    pan: [0.0; 2],
                    warp: vec![0.0; lfos].into(),
                    lfo_phase: vec![0.0; lfos].into(),
                    chaos: vec![modulators::CHAOS_START; lfos].into(),
                    stretch: vec![modulators::EnvScale::UNITY; envelopes].into(),
                    release_base: 0,
                    slide: None,
                    start_frame: 0.0,
                    followers,
                    follower_vals: vec![0.0f32; max_followers].into_boxed_slice(),
                    base_step_cache: (f64::NAN, 0.0, 1.0),
                    #[cfg(feature = "trace")]
                    pending_trace_cc: std::cell::Cell::new(0),
                }
            })
            .collect();
        let buses = BusState::all(&plan, rate);
        let notes = Ledger::new(plan.notes);
        let capacity = notes.capacity();
        // `$NUM_GROUPS` counts every group, those without zones too (measured).
        let groups = plan
            .zones
            .iter()
            .map(|z| z.group as usize + 1)
            .max()
            .unwrap_or(0)
            .max(plan.groups.len());
        let script_count = plan.scripts.len();
        let vms = plan.scripts.iter().map(|s| Some(s.build_vm())).collect();
        let co_frames: Box<[Box<[Option<CallbackFrame>]>]> = plan
            .scripts
            .iter()
            .map(|s| vec![None; s.coroutine_capacity()].into_boxed_slice())
            .collect();
        let co_wait_streak: Box<[Box<[u32]>]> = co_frames
            .iter()
            .map(|f| vec![0u32; f.len()].into_boxed_slice())
            .collect();
        let mut total_mask_slots = capacity + 1;
        let co_mask_base: Box<[usize]> = co_frames
            .iter()
            .map(|f| {
                let base = total_mask_slots;
                total_mask_slots += f.len();
                base
            })
            .collect();
        let linked_cap = 64usize.max(
            plan.scripts
                .iter()
                .map(|s| s.links.len())
                .sum::<usize>()
                .saturating_mul(4),
        );
        let timers = vec![[None; 2]; plan.scripts.len()].into();
        let ui = kontra_script_ui::Store::new(
            (plan.scripts.iter()).map(|s| (s.controls.cells.len(), s.controls.entries.as_slice())),
        );
        let zone_index = Arc::new(plan::ZoneIndex::new(&plan.zones));
        let release_zones = plan.zones.iter().any(|z| z.trigger == Trigger::Release);
        let has_repeat_cuts = plan.zones.iter().any(|z| z.repeat_cuts);
        let has_sidechain_mods = shared.iter().any(|g| g.has_mod(mod_bits::SIDECHAIN));
        let has_plan_special_bus = plan
            .buses
            .iter()
            .any(|b| matches!(b.output, ir::Bus::BYPASS_INSERTS | ir::Bus::DIRECT_MAIN));
        // A plan without a graph of its own routes its buses: the lowered
        // graph, which a cyclic one also falls back to.
        use kontra_racks::graph::GraphRuntime;
        let span = MAX_SPAN as usize;
        let compile = |g: &ir::AudioGraph| GraphRuntime::new(g, rate, span, &plan.impulses);
        let lowered = || GraphRuntime::lowered(&plan, rate, span, &plan.impulses);
        let (graph, graph_error) = match plan.graph.as_ref().map(compile) {
            Some(Ok(rt)) => (rt, None),
            Some(Err(node)) => (
                lowered(),
                Some(format!("audio graph contains a cycle at node {}", node.0)),
            ),
            None => (lowered(), None),
        };
        let group_mix: Box<[Box<[[f32; 2]]>]> = if graph.has_group_inputs() {
            (0..groups).map(|_| stereo_span()).collect()
        } else {
            Box::new([])
        };
        let group_mix_dirty_len: Box<[usize]> = vec![0; group_mix.len()].into_boxed_slice();
        let dirty_groups = Vec::with_capacity(group_mix.len());
        let bus_dirty_len: Box<[usize]> = vec![0; plan.buses.len()].into_boxed_slice();
        let dirty_buses = Vec::with_capacity(plan.buses.len());
        let has_followers = max_followers > 0;
        let follower_scratch = stereo_span();
        let has_direct_out = shared.iter().any(|g| g.direct_out.is_some());
        let direct_bypass_mix = stereo_span();
        // Scripts may route a group to any output stem after init (`Out 2`…
        // `Out 16`), so keep every direct-output lane preallocated.
        let max_direct_stem = usize::from(Plan::STEMS) - 1;
        let direct_stem_mix: Box<[Box<[[f32; 2]]>]> =
            (0..max_direct_stem).map(|_| stereo_span()).collect();
        let direct_stem_dirty = vec![0usize; max_direct_stem].into_boxed_slice();
        let lp_batch_bufs = vec![[[0.0f32; 2]; MAX_SPAN as usize]; 8];
        let lp_amp_bufs = vec![[[0.0f32; 2]; MAX_SPAN as usize]; 8];
        zone_edits::init_empty_sample();
        let group_evicted = vec![false; plan.groups.len()].into_boxed_slice();
        let mut script_channels = [None; 16];
        for (slot, script) in plan.scripts.iter().enumerate() {
            if let (Some(dst), Some(ch)) = (script_channels.get_mut(slot), script.midi_channel) {
                *dst = Some(ch);
            }
        }
        let extras = kontra_behaviour::ScriptExtras::new(groups, &plan.groups);
        let voice_pool_scratch =
            racks::pool::VoicePoolScratch::new(buses.len().max(1), MAX_SPAN as usize);
        let mut engine = Self {
            #[cfg(feature = "trace")]
            trace: _trace_capacity.map(trace::Trace::new),
            now: SampleTime(0),
            rate: rate.max(1),
            tempo: 120.0,
            mouse_event_type: 0,
            transport: transport::Transport::new(plan.scripts.len()),
            script_mods: ledger::script_ramps(&plan),
            ramping_until: 0,
            // A key-up for each note plus both pedal releases on every channel.
            queue: EventQueue::with_release_reserve(
                plan.queue,
                plan.notes + 2 * kontra_behaviour::CHANNELS,
            ),
            hits: Vec::with_capacity(notes.capacity()),
            admission: vec![admit::Mark::default(); capacity].into_boxed_slice(),
            mark_epoch: 0,
            ended: Vec::with_capacity(notes.capacity()),
            behaviour: Behaviour::new(&plan),
            notes,
            plan,
            loaded: Vec::with_capacity(fx_types::REQUESTS),
            wanted: Vec::new(),
            requests: Vec::with_capacity(fx_types::REQUESTS),
            staged_fx: Vec::with_capacity(fx_types::REQUESTS),
            bus_outputs: vec![None; buses.len()].into_boxed_slice(),
            recall_epoch: 0,
            sent: Sent::default(),
            zone_edits: Vec::with_capacity(zone_edits::ZONE_EDITS),
            unpurges: Vec::with_capacity(group_evicted.len().max(256)),
            unpurge_queued: vec![false; group_evicted.len()].into_boxed_slice(),
            purges: Vec::with_capacity(group_evicted.len().max(256)),
            group_evicted,
            zone_refused: vec![0; script_count].into(),
            block_end: SampleTime(0),
            block_turns: 0,
            fuel: 0,
            release_zones,
            has_repeat_cuts,
            has_sidechain_mods,
            has_plan_special_bus,
            has_fx_meters: false,
            keys_down: (u64::MAX, 0),
            zone_index,
            zones_edited: false,
            note_length: false,
            stream,
            voices,
            voice_scratch: Scratch::allocate(),
            buses,
            pedal: [false; kontra_behaviour::CHANNELS],
            pedal_raw: [false; kontra_behaviour::CHANNELS],
            sostenuto: [false; kontra_behaviour::CHANNELS],
            stats: Stats::default(),
            vms,
            script_bypassed: vec![false; script_count].into(),
            co_frames,
            co_wait_streak,
            in_dispatch: false,
            deferred_refresh_all: false,
            deferred_refresh_cc: 0,
            deferred_ch_dirty: 0,
            deferred_ch_cc: [0; kontra_behaviour::CHANNELS],
            routes_moved: None,
            route_tags: route_tags::RouteTags::of_groups(&shared),
            mod_index: shared
                .iter()
                .map(kontra_plan::modulation::GroupModIndex::of)
                .collect(),
            groups: shared,
            has_followers,
            follower_scratch,
            direct_bypass_mix,
            direct_bypass_dirty: 0,
            direct_stem_mix,
            direct_stem_dirty,
            has_direct_out,
            lp_batch_bufs,
            lp_amp_bufs,
            batch_buckets: filters::BatchBuckets::new(),
            voice_pool_scratch,
            glides: [glide::Latest::default(); glide::SCOPES],
            heard: [None; 2],
            lines: vec![mono::Line::default(); mono::LINES].into(),
            only_voice_group: None,
            voice_groups,
            note_seen: vec![0; capacity].into(),
            note_stamp: 0,
            running: Running::IDLE,
            pending: Vec::with_capacity(capacity),
            linked: VecDeque::with_capacity(linked_cap),
            forward: Vec::with_capacity(capacity),
            pgs: pgs::Pgs::new(),
            timers,
            stop_waits: Vec::with_capacity(16),
            masks: GroupMasks::new(total_mask_slots, groups),
            cb_mask_slot: capacity,
            co_mask_base,
            selected_groups: vec![true; groups].into(),
            targets_scratch: Vec::with_capacity(capacity),
            warp_scratch: vec![0.0; lfos].into(),
            group_span: modulators::GroupSpanCache::new(groups),
            eq_span: voice_rack::EqSpanCache::new(groups),
            lfo_phase_scratch: vec![0.0; lfos].into(),
            stretch_scratch: vec![modulators::EnvScale::UNITY; envelopes].into(),
            refresh_later: Vec::with_capacity(64),
            cc_values: Box::new([[0; 130]; kontra_behaviour::CHANNELS]),
            rpn_nrpn: [None; kontra_behaviour::CHANNELS],
            next_midi_id: 1,
            poly_at: [0; 128],
            last_key_velocity: [0; 128],
            in_relay: false,
            relay_cc: None,
            voice_limits: kontra_vm::midi::VL_DEFAULT,
            voice_limit_set: [false; 2],
            midi_made: (0, [[0; 4]; midi_in::MADE]),
            timer_at: SampleTime(0),
            last_message: Text::EMPTY,
            recall: Recall::Restart,
            recalled: Box::new([]),
            building: true,
            reloaded: Vec::new(),
            midi: midi_object::Object::new(),
            files: Vec::with_capacity(script_files::FILES),
            picked: Vec::with_capacity(script_files::FILES),
            diagnostics: Default::default(),
            memo: Default::default(),
            evaluation: Default::default(),
            ui,
            ids: callbacks::Ids::START,
            wall_start: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0)),
            instrument: Level::panned(ir::common::DB_GAIN.eval_unclamped(out.volume_db), out.pan),
            expression: 1.0,
            balance: out.balance,
            output: kontra_dsp::core::Fader::new(rate, out.volume_tau_ms, out.pan_slew_ms),
            rack,
            sends,
            taps,
            main,
            knobs,
            knob_reads,
            knob_targets,
            knob_sums,
            knob_moved_scratch,
            chains: Vec::new(),
            group_chain: Box::new([]),
            group_private: Box::new([]),
            group_moved: Box::new([]),
            moved_groups: Vec::new(),
            group_owned_off: Box::new([]),
            group_owned_chains: Box::new([]),
            awake_chains: Vec::new(),
            chain_awake: Box::new([]),
            live_end: 0,
            slot_queues: admit::Queues::new(pool),
            group_slots: refresh::GroupSlots::new(groups, pool),
            groups_moved: false,
            mod_name_index,
            voice_units: Box::new([]),
            group_split: Box::new([]),
            scratch: stereo_span(),
            graph,
            graph_error,
            reroute: None,
            group_mix,
            group_mix_dirty_len,
            dirty_groups,
            bus_dirty_len,
            dirty_buses,
            graph_redirected: false,
            stage_timing: false,
            stage_ns: [0; 6],
            dispatch_ns: None,
            global_key: 0,
            global_scale: 0,
            voice_ordinal: 0,
            legato_ordinal: 0,
            async_subs: Vec::with_capacity(16),
            group_voice_group: vec![None; groups].into(),
            script_channels,
            aux_mix: std::array::from_fn(|_| stereo_span()),
            aux_dirty: [0; AUX_CHANNELS],
            aux_peaks: [[0.0; 2]; AUX_CHANNELS],
            tick_pos: 0.0,
            tick_waits: Vec::with_capacity(128),
            running_co: None,
            pending_multi_pars: Vec::with_capacity(64),
            extras,
        };
        for g in &mut engine.groups {
            g.held.reserve(16);
        }
        for (ch_idx, ch) in engine.cc_values.iter_mut().enumerate() {
            (ch[7], ch[11]) = (100, 127);
            let relays = engine.plan.relays.iter().filter_map(|r| r.on.cc_initial());
            for (cc, v) in engine.plan.initial_ccs.iter().copied().chain(relays) {
                if cc < 128
                    && let Some(slot) = ch.get_mut(usize::from(cc))
                {
                    *slot = v.min(127);
                    engine.behaviour.set_cc(ch_idx as u8, cc, v.min(127));
                }
            }
        }
        let plan = Arc::clone(&engine.plan);
        for (slot, script) in (0u8..).zip(&plan.scripts) {
            if let Some(init) = script.callbacks.init {
                engine.run_callback(slot, init, Running::new(CallbackContext::Init));
            }
            engine.restore_after_init(slot);
            engine.persistence_changed(slot);
        }
        // A preset recalled onto the loaded instrument: scripts that keep
        // their state see its values land again and their callback run once
        // more (a script that restarts was just started on them).
        // ponytail: `on init` reads the preset's values, not the base's own.
        if plan.recalled && engine.recall.keeps_state() {
            for (slot, script) in (0u8..).zip(&plan.scripts) {
                engine.write_saved(slot, &script.restore, &script.restore_texts);
                engine.persistence_changed(slot);
            }
        }
        engine.run_load_waits();
        engine.zones_moved();
        engine.pgs.prepare_runtime();
        // `on init` routed a bus to another stem: lower its graph again.
        if !Arc::ptr_eq(&plan, &engine.plan) && engine.plan.graph.is_none() {
            let p = &engine.plan;
            engine.graph = GraphRuntime::lowered(p, engine.rate, span, &p.impulses);
        }
        engine.building = false;
        engine.rebuild_racks();
        engine.build_chains();
        engine.refresh_fx_meters_flag();
        engine.follow_knobs(true);
        engine
    }

    #[must_use]
    pub fn now(&self) -> SampleTime {
        self.now
    }
    #[must_use]
    pub fn stats(&self) -> Stats {
        self.stats
    }
    /// When `true`, every note stops at note-off over [`NOTE_LENGTH_FADE_SECONDS`].
    pub fn set_note_length(&mut self, on: bool) {
        self.note_length = on;
    }
    #[must_use]
    pub const fn note_length(&self) -> bool {
        self.note_length
    }
    /// Enables or disables lightweight per-stage timing telemetry in [`Self::process_multi`].
    pub fn set_stage_timing(&mut self, enabled: bool) {
        self.stage_timing = enabled;
        if !enabled {
            self.stage_ns = [0; 6];
        }
    }
    /// Per-stage timings (ns): `[Script/Events, Mod/Control, Voice, Filters, Groups, Bus/Master]`.
    #[must_use]
    pub fn last_stage_ns(&self) -> [u64; 6] {
        self.stage_ns
    }
    /// Host notes that ended during the last [`Engine::process`] (CLAP note end).
    #[must_use]
    pub fn ended(&self) -> &[HostNote] {
        &self.ended
    }
    fn live_voices(&self) -> &[Slot] {
        self.voices
            .get(..self.live_end.min(self.voices.len()))
            .unwrap_or_default()
    }
    /// Voices sounding, fading ones included.
    #[must_use]
    pub fn active_voices(&self) -> usize {
        self.live_voices()
            .iter()
            .filter(|s| s.voice.is_active())
            .count()
    }
    /// Voices sounding and not fading out: what polyphony counts.
    #[must_use]
    pub fn playing_voices(&self) -> usize {
        self.live_voices()
            .iter()
            .filter(|s| s.voice.is_active() && !s.voice.is_ending())
            .count()
    }
    /// The controller's current value on the active channel (129 is channel pressure).
    #[must_use]
    pub fn controller(&self, cc: usize) -> Option<u8> {
        self.cc_values
            .get(usize::from(self.behaviour.channel))
            .and_then(|ch| ch.get(cc))
            .copied()
    }
    /// The current articulation keyswitch.
    #[must_use]
    pub fn keyswitch(&self) -> Option<u8> {
        self.behaviour.keyswitch
    }
    /// Renders `out.len()` frames from [`Engine::now`], applying each input at its sample time.
    pub fn process(&mut self, out: &mut [[f32; 2]], input: &[Timed<Event>]) {
        self.process_multi(&mut [out], input);
    }
    /// Renders `out` with a rack-level [`MultiBridge`] attached for `.nkm` multi-scripts.
    pub fn process_with_bridge(
        &mut self,
        out: &mut [[f32; 2]],
        input: &[Timed<Event>],
        bridge: &mut (dyn MultiBridge + '_),
    ) {
        self.drain_multi_pars(bridge);
        self.process_multi_inner(&mut [out], input, Some(bridge));
    }
    /// Number of stereo output stems addressed by this engine's compiled [`ir::AudioGraph`].
    #[must_use]
    pub fn output_count(&self) -> usize {
        let live_bus = self
            .bus_outputs
            .iter()
            .copied()
            .flatten()
            .filter(|&s| s > 0 && s < Plan::STEMS)
            .map(|s| usize::from(s) + 1)
            .max()
            .unwrap_or(1);
        let graph = self.graph.output_count().max(1).max(live_bus);
        if self.has_direct_out {
            graph.max(1 + self.direct_stem_mix.len())
        } else {
            graph
        }
    }
    /// Maximum stereo stems selectable during the next block via `$ENGINE_PAR_OUTPUT_CHANNEL`.
    #[must_use]
    pub fn selectable_outputs(&self) -> usize {
        self.graph
            .output_count()
            .max(1 + self.direct_stem_mix.len())
    }
    /// Whether the engine runs any instrument script that could reroute outputs.
    #[must_use]
    pub fn has_scripts(&self) -> bool {
        !self.plan.scripts.is_empty()
    }
    /// Renders multi-output stereo stems (`outputs[0]` = Main Out; zero audio-thread alloc).
    pub fn process_multi(&mut self, outputs: &mut [&mut [[f32; 2]]], input: &[Timed<Event>]) {
        Self::with_denormal_guard(|| self.process_multi_inner(outputs, input, None));
    }

    fn process_multi_inner<'b>(
        &mut self,
        outputs: &mut [&mut [[f32; 2]]],
        input: &[Timed<Event>],
        mut bridge: Option<&mut (dyn MultiBridge + 'b)>,
    ) {
        let timing = self.stage_timing;
        if let Some(times) = &mut self.dispatch_ns {
            times.fill(0);
        }
        if timing {
            self.stage_ns = [0; 6];
        }
        let frames = outputs.iter().map(|b| b.len()).min().unwrap_or(0);
        for out in outputs.iter_mut() {
            if let Some(s) = out.get_mut(..frames) {
                s.fill([0.0; 2]);
            }
        }
        let t_script = timing.then(std::time::Instant::now);
        self.ended.clear();
        if self.extras.tools_or_leap_active() {
            self.enqueue_with_k8_tools(input, frames);
        } else {
            for e in input {
                if !self.queue.push(e.at, Work::Input(e.body)) {
                    self.stats.events_refused += 1;
                }
            }
        }
        let start = self.now;
        let end = start.advance(Frames(u32::try_from(frames).unwrap_or(u32::MAX)));
        self.block_end = end;
        self.block_turns = 0;
        for vm in self.vms.iter_mut().flatten() {
            vm.begin_block();
        }
        filters::add_ns(&mut self.stage_ns[0], t_script);
        let has_knob_mods = !self.plan.knob_mods.is_empty();
        while self.now < end {
            // One frame runs at most a queue's worth of resumes: a script
            // chain of sub-frame waits goes on the next control grid, never spins here.
            let t_disp = timing.then(std::time::Instant::now);
            let mut resumes = 0;
            self.in_dispatch = true;
            while let Some((due, work)) = self.queue.pop_due(self.now) {
                if let Work::Resume(..) = work {
                    resumes += 1;
                    if resumes > self.queue.capacity() {
                        let next_grid = SampleTime((self.now.0 / MAX_SPAN + 1) * MAX_SPAN);
                        let next = queue::Due::at(next_grid);
                        self.stats.resumes_deferred += 1;
                        if !self.queue.push_due(next, work) {
                            self.stats.events_refused += 1;
                        }
                        continue;
                    }
                }
                self.dispatch_with_bridge(due, work, bridge.as_deref_mut());
            }
            self.in_dispatch = false;
            if self.deferred_refresh_all {
                self.deferred_ch_dirty = 0;
                self.deferred_ch_cc.fill(0);
            } else if self.deferred_refresh_cc != 0 && self.deferred_ch_dirty != 0 {
                let global_cc = self.deferred_refresh_cc;
                let mut dirty = self.deferred_ch_dirty;
                while dirty != 0 {
                    let ch = dirty.trailing_zeros() as usize;
                    dirty &= dirty - 1;
                    if let Some(slot) = self.deferred_ch_cc.get_mut(ch) {
                        *slot &= !global_cc;
                    }
                }
            }
            self.flush_deferred_refreshes();
            self.flush_deferred_channel_refreshes();
            filters::add_ns(&mut self.stage_ns[0], t_disp);
            let until = self
                .queue
                .next_at()
                .map_or(end, |at| at.min(end))
                // Spans end on a fixed grid, so timed modulators move at the
                // same samples whatever the host's block size.
                .min(SampleTime((self.now.0 / MAX_SPAN + 1) * MAX_SPAN));
            let len = (until.0 - self.now.0) as usize;
            self.render_span(len);
            let t_ctrl = timing.then(std::time::Instant::now);
            self.advance_transport(len);
            filters::add_ns(&mut self.stage_ns[1], t_ctrl);
            let from = (self.now.0 - start.0) as usize;
            let t_bus = timing.then(std::time::Instant::now);
            self.mix_out_multi(outputs, from, len);
            Reroute::step(&mut self.reroute, len);
            filters::add_ns(&mut self.stage_ns[5], t_bus);
            if has_knob_mods {
                let t_knob = timing.then(std::time::Instant::now);
                self.follow_knobs(false);
                filters::add_ns(&mut self.stage_ns[1], t_knob);
            }
            self.now = until;
        }
        Reroute::finish(
            &mut self.reroute,
            &mut self.graph,
            &mut self.buses,
            &mut self.bus_outputs,
        );
        if self.extras.leap.has_active_audio_fx()
            && let Some(main_out) = outputs.first_mut().and_then(|o| o.get_mut(..frames))
        {
            self.extras
                .leap
                .process_fx_block(main_out, self.rate as f32, self.tempo);
        }
        let t_end = timing.then(std::time::Instant::now);
        self.end_silent_notes();
        filters::add_ns(&mut self.stage_ns[0], t_end);
    }

    fn dispatch(&mut self, due: queue::Due, work: Work) {
        self.dispatch_with_bridge(due, work, None);
    }

    fn dispatch_with_bridge<'b>(
        &mut self,
        due: queue::Due,
        work: Work,
        bridge: Option<&mut (dyn MultiBridge + 'b)>,
    ) {
        let event = match work {
            Work::Input(event) => event,
            Work::Resume(slot, co, wait) => {
                return self.resume_with_bridge(slot, co, wait, due, bridge);
            }
            Work::Release(note, epoch) => {
                if self.notes.get(note).is_some_and(|n| n.end_epoch == epoch) {
                    self.end_note(note);
                }
                return;
            }
            Work::ParentUp(note) => return self.parent_up(note),
            Work::PgsChanged => return self.run_pgs_changed(),
            Work::Controller {
                controller,
                value,
                dial,
            } => {
                self.set_controller(i32::from(controller), i32::from(value));
                if dial {
                    self.sent.keep(controller, value.clamp(0, 127) as u8);
                }
                return;
            }
            Work::PolyAt {
                channel,
                key,
                value,
            } => return self.set_poly_at(channel, key, value),
            Work::Listen {
                slot,
                signal,
                generation,
            } => return self.listen_with_bridge(slot, signal, generation, bridge),
            Work::Async { slot, id, exit } => return self.async_complete(slot, id, exit),
        };
        if let Some(event) = self.through_midi_in_with_bridge(event, &mut Self::apply, bridge) {
            self.apply(event);
        }
    }

    /// An event the scripts' `on midi_in` let through.
    fn apply(&mut self, event: Event) {
        match event {
            Event::NoteOn {
                note,
                velocity,
                tune,
            } => self.note_on(note, velocity, tune),
            Event::NoteOff(pattern) => self.note_off(pattern, None),
            Event::NoteOffVelocity(pattern, velocity) => self.note_off(pattern, Some(velocity)),
            Event::Choke(pattern) => self.choke(pattern),
            Event::Expression(pattern, expression) => self.expression(pattern, expression),
            Event::PerNoteCc {
                pattern,
                registered,
                index,
                value,
            } => self.per_note_cc(pattern, registered, index, value),
            Event::Ump(words) => self.ump(words),
        }
    }

    fn fade_frames(&self) -> u32 {
        (FADE_SECONDS * f64::from(self.rate)) as u32
    }

    pub(crate) fn note_length_fade_frames(&self) -> u32 {
        (NOTE_LENGTH_FADE_SECONDS * f64::from(self.rate))
            .round()
            .max(2.0) as u32
    }

    fn note_on(&mut self, host: HostNote, velocity: f64, tune: f64) {
        let ch = usize::from(host.port_channel());
        if self.plan.sustain_pedal == SustainPedal::SustainNoRetrigger
            && self.pedal.get(ch) == Some(&true)
        {
            let mut hits = std::mem::take(&mut self.hits);
            self.notes.select(&mut hits, |n| {
                !n.released && n.host.port_channel() == host.port_channel() && n.key == host.key
            });
            let suppressed = !hits.is_empty();
            for &nr in &hits {
                if let Some(n) = self.notes.get_mut(nr) {
                    n.host.id = host.id;
                    n.host.clap = host.clap;
                    n.key_up = false;
                    n.pedal_held = false;
                }
            }
            self.hits = hits;
            if suppressed {
                return;
            }
        }
        if !self.in_relay {
            self.behaviour.sd3.record_note_on(host.key, self.now.0);
            self.extras.trigger_control_key(host.key);
            if let Some(v) = self.last_key_velocity.get_mut(usize::from(host.key)) {
                *v = (velocity.clamp(0.0, 1.0) * 127.0).round().clamp(1.0, 127.0) as u8;
            }
        }
        if self.relay_cc.is_none() {
            self.behaviour
                .play(&self.plan, host.key, host.port_channel());
        }
        // A script that plays its own release notes: the key going down
        // starts its release-trigger counter, not the notes it plays.
        if self.plan.release_zones == ReleaseZones::WithNote
            && let Some(r) = self.behaviour.rls_reset.get_mut(usize::from(host.key))
        {
            *r = self.now.0;
        }
        let draw = self.behaviour.draw(host.key);
        let mut incoming = Note::new(host, velocity, tune, self.now, draw);
        if self.relay_cc.is_some() {
            incoming.releases = Releases::Never;
        }
        let Some(note) = self.admit(incoming) else {
            self.stats.notes_refused += 1;
            return;
        };
        self.masks.reset(note.slot());
        // A key played again fades active non-ending voices of that key that say so.
        let live_end = self.live_end.min(self.voices.len());
        if self.has_repeat_cuts && live_end > 0 {
            let (fade, plan) = (self.fade_frames(), self.plan.clone());
            for i in 0..live_end {
                let cut = self.voices.get(i).is_some_and(|s| {
                    s.voice.is_active()
                        && !s.voice.is_ending()
                        && (s.note.filter(|&n| n != note))
                            .and_then(|n| self.notes.get(n))
                            .is_some_and(|n| n.key == host.key)
                        && plan.zones.get(s.zone).is_some_and(|z| z.repeat_cuts)
                });
                if cut {
                    let _ = self.fade_voice(i, fade);
                }
            }
        }
        self.hear(note, host.key);
        self.pass_note(note);
        self.start_pending();
        if !self.in_relay {
            self.check_held_pressure_grab(note, host.port_channel(), host.key);
        }
    }

    /// Starts every zone `accept`s whose rules match the note, all at now.
    /// `attack` steps round-robin counters; release triggers re-read the attack's draw.
    /// Makes room for one more voice in `group` under its polyphony limit.
    fn limit_group(&mut self, group: u32) {
        let live_end = self.live_end.min(self.voices.len());
        if live_end == 0 {
            return;
        }
        let Some(&(_, limit)) = self.plan.polyphony.iter().find(|(g, _)| *g == group) else {
            return;
        };
        let plan = self.plan.clone();
        let in_group = |s: &Slot| {
            s.voice.is_active()
                && !s.voice.is_ending()
                && plan.zones.get(s.zone).is_some_and(|z| z.group == group)
        };
        let live = self.voices.get(..live_end).unwrap_or_default();
        if live.iter().filter(|s| in_group(s)).count() < usize::from(limit) {
            return;
        }
        std::hint::cold_path();
        let oldest = (live.iter().enumerate())
            .filter(|(_, s)| in_group(s))
            .min_by_key(|(_, s)| (!s.voice.is_released(), s.started));
        if let Some((index, _)) = oldest {
            self.steal(index, self.fade_frames());
        }
    }

    fn note_off(&mut self, pattern: HostPattern, release_velocity: Option<f64>) {
        let mut hits = std::mem::take(&mut self.hits);
        self.notes.matching(pattern, &mut hits);
        for &note in &hits {
            let Some(n) = self.notes.get_mut(note) else {
                continue;
            };
            if n.is_up() {
                continue;
            }
            if let Some(v) = release_velocity {
                n.release_velocity = v.clamp(0.0, 1.0) as f32;
            }
            let since = self
                .behaviour
                .rls_reset
                .get(usize::from(n.key))
                .copied()
                .unwrap_or(n.at.0);
            n.held = self.now.0.saturating_sub(since) as f32 / self.rate as f32;
            let channel = n.host.port_channel();
            // `%KEY_DOWN` reads 0 in the key's own `on release`.
            n.key_up = true;
            if release_velocity.is_some() {
                self.refresh_note(note, None);
            }
            if let Some(slot) = self.release_callbacks(note) {
                // The key is up whatever the script does with its event:
                // a `play_note(.., -1)` child still ends (KSP manual,
                // play_note), through its own release callbacks.
                let script = self.plan.scripts.get(usize::from(slot));
                if script.is_some_and(|s| s.held_release_ends_children) {
                    self.end_children(note);
                }
                if !self.note_length {
                    continue;
                }
            }
            let sustain_down = self.pedal.get(usize::from(channel)) == Some(&true);
            let sostenuto_held = self.notes.get(note).is_some_and(|n| n.sostenuto_held);
            if sustain_down {
                // The key is up (KSP manual): only its sound is held.
                if let Some(n) = self.notes.get_mut(note) {
                    n.pedal_held = true;
                }
            } else if !sostenuto_held {
                self.release(note);
            }
        }
        self.hits = hits;
        self.release_group_note_off(pattern);
        if let Ok(key) = u8::try_from(pattern.key) {
            let host = HostNote {
                port: u8::try_from(pattern.port).unwrap_or(0),
                channel: u8::try_from(pattern.channel).unwrap_or(0),
                key,
                id: Self::RELAY_NOTE_ID,
                clap: false,
            };
            self.relay(host.port_channel(), key, |on| on == ir::RelayOn::NoteOff);
        }
    }

    const RELAY_NOTE_ID: i32 = i32::MAX;

    fn run_relays(
        &mut self,
        channel: u8,
        vel: u8,
        mut pick: impl FnMut(&[NoteRelay], usize, NoteRelay) -> Option<Option<(u8, u8, u8)>>,
    ) {
        if self.in_relay || self.plan.relays.is_empty() {
            return;
        }
        self.in_relay = true;
        let (port, ch, id) = (channel / 16, channel % 16, Self::RELAY_NOTE_ID);
        for i in 0..self.plan.relays.len() {
            let Some(&r) = self.plan.relays.get(i) else {
                break;
            };
            let Some(cc_scope) = pick(&self.plan.relays, i, r) else {
                continue;
            };
            let base = r.velocity.unwrap_or(vel);
            let v = match r.velocity_scale {
                Some(s) if s.is_finite() => (f32::from(base) * s).round().clamp(1.0, 127.0) as u8,
                _ => base.clamp(1, 127),
            };
            let (key, clap) = (r.target_key, false);
            self.relay_cc = cc_scope;
            self.note_on(
                HostNote {
                    port,
                    channel: ch,
                    key,
                    id,
                    clap,
                },
                f64::from(v) / 127.0,
                0.0,
            );
            self.relay_cc = None;
            let (port, channel, key) = (port.into(), ch.into(), key.into());
            self.note_off(
                HostPattern {
                    port,
                    channel,
                    key,
                    id,
                    clap,
                },
                None,
            );
        }
        self.in_relay = false;
    }
    pub(crate) fn relay(&mut self, channel: u8, key: u8, fires: impl Fn(ir::RelayOn) -> bool) {
        let vel = self
            .last_key_velocity
            .get(usize::from(key))
            .copied()
            .unwrap_or(1);
        self.run_relays(channel, vel, |_, _, r| {
            (r.source_key == key && fires(r.on)).then_some(None)
        });
    }
    pub(crate) fn cc_relays(&mut self, channel: u8, cc: u8, before: u8, value: u8) {
        self.run_relays(channel, 127, |relays, i, r| {
            let scope = r.on.cc_entered(cc, before, value)?;
            let dup = relays.get(..i).is_some_and(|prev| {
                prev.iter().any(|p| {
                    p.on.same_cc_bucket(r.on)
                        && p.target_key == r.target_key
                        && p.velocity == r.velocity
                })
            });
            (!dup).then_some(scope)
        });
    }

    /// Fires the aftertouch relays whose threshold `key`'s pressure crossed
    /// on its way up from `before` to `value`, respecting the 10 ms debounce window.
    pub(crate) fn pressure_relays(&mut self, channel: u8, key: u8, before: u8, value: u8) {
        if self
            .behaviour
            .sd3
            .within_choke_debounce(key, self.now.0, self.rate)
        {
            return;
        }
        self.relay(channel, key, |on| {
            matches!(on, ir::RelayOn::Aftertouch { threshold } if before <= threshold && value > threshold)
        });
    }

    /// Reads the current SD3 drum playback state (debounce / hi-hat chick/splash/transmute).
    #[must_use]
    pub fn drum_laws(&self) -> &kontra_behaviour::sd3::DrumLaws {
        &self.behaviour.sd3
    }
    /// Configures hi-hat pedal curve, `TRANSMUTE` crossfade, and chick/splash parameters.
    pub fn set_hat_config(&mut self, hat: kontra_behaviour::sd3::HatConfig) {
        self.behaviour.sd3.hat = hat;
    }

    /// A script note's note-off (its duration, `note_off`, or its parent's
    /// release): like a key-up it runs the release callback, which cannot
    /// ignore it, then releases the note (KSP manual, note_off and play_note).
    fn end_note(&mut self, note: NoteRef) {
        let Some(n) = self.notes.get(note).copied() else {
            return;
        };
        if n.released {
            return;
        }
        if n.origin != Origin::Host {
            self.release_callbacks(note);
        } else if !n.key_up {
            // A script `note_off` on a held host note runs `on release` once
            // and marks the key up so the later host note-off won't double-fire.
            if let Some(live) = self.notes.get_mut(note) {
                live.key_up = true;
            }
            self.release_callbacks(note);
        }
        self.release(note);
    }

    /// A `play_note(.., -1)` child's parent is released: its release
    /// callbacks run, and one that ignores it keeps it playing until a
    /// `note_off` (Una Corda's pedal holds its dry tones this way; native
    /// rings on, and stops at the pedal-up `note_off`).
    fn parent_up(&mut self, note: NoteRef) {
        match self.notes.get(note) {
            Some(n) if !n.released && !n.key_up => {}
            _ => return,
        }
        if let Some(slot) = self.release_callbacks(note) {
            if let Some(n) = self.notes.get_mut(note) {
                n.key_up = true;
            }
            // As for a held key-up: its own children still end (note_off).
            let script = self.plan.scripts.get(usize::from(slot));
            if script.is_some_and(|s| s.held_release_ends_children) {
                self.end_children(note);
            }
            if self.note_length {
                self.release(note);
            }
        } else {
            self.release(note);
        }
    }

    /// Schedules `note` to end at `at`, superseding any earlier scheduled release.
    pub(crate) fn queue_end_at(&mut self, note: NoteRef, at: SampleTime) {
        let Some(n) = self.notes.get_mut(note) else {
            return;
        };
        let next_epoch = n.end_epoch.wrapping_add(1);
        if self.queue.push(at, Work::Release(note, next_epoch)) {
            n.end_epoch = next_epoch;
        } else {
            self.stats.events_refused += 1;
            if at <= self.now {
                n.end_epoch = next_epoch;
                self.release(note);
            }
        }
    }

    /// Releases a note's voices and starts its release triggers.
    fn release(&mut self, note: NoteRef) {
        let Some(n) = self.notes.get_mut(note) else {
            return;
        };
        if n.released {
            return;
        }
        n.released = true;
        n.pedal_held = false;
        n.sostenuto_held = false;
        let snapshot = *n;
        self.mono_release(note);
        let live_end = self.live_end.min(self.voices.len());
        if self.note_length {
            let fade = self.note_length_fade_frames();
            for slot in self.voices.iter_mut().take(live_end) {
                if slot.note == Some(note) && slot.voice.is_active() {
                    slot.voice.fade(kontra_voice::FadeTarget::End, fade);
                }
            }
            self.end_children(note);
            return;
        }
        // Each voice's envelope stretches with their releases read again.
        let mut stretch = std::mem::take(&mut self.stretch_scratch);
        for i in 0..live_end {
            let Some((zone_idx, age, release_base)) = self
                .voices
                .get(i)
                .filter(|s| s.note == Some(note) && !s.voice.is_released())
                .map(|s| (s.zone, self.slot_age(s), s.release_base))
            else {
                continue;
            };
            let one_shot = self.plan.zones.get(zone_idx).is_some_and(|z| z.one_shot);
            let key_up = if one_shot {
                KeyUp::PlayOn
            } else {
                KeyUp::Release
            };
            for (s, was) in stretch.iter_mut().zip(age.stretch) {
                *s = *was;
            }
            let (rel_frames, restretched) = self
                .plan
                .zones
                .get(zone_idx)
                .map(|z| {
                    (
                        self.release_frames(z, &snapshot, age, release_base),
                        self.release_stretches(z, &snapshot, age, &mut stretch),
                    )
                })
                .unwrap_or((None, false));
            if let Some(slot) = self.voices.get_mut(i) {
                if let Some(frames) = rel_frames {
                    slot.voice.set_release_frames(frames);
                }
                if restretched {
                    stretch = std::mem::replace(&mut slot.stretch, stretch);
                }
                slot.voice.key_up(self.now.0, key_up);
            }
        }
        self.stretch_scratch = stretch;
        if self.plan.release_zones == ReleaseZones::AtRelease
            && self.notes.get(note).map(|n| n.releases) == Some(Releases::OnRelease)
        {
            self.start_zones(note, false, |trigger| trigger == Trigger::Release);
        }
        self.end_children(note);
    }

    /// Ends the script notes played for the length of `note`.
    fn end_children(&mut self, note: NoteRef) {
        // No scratch list: a full queue releases a child at once, which ends
        // its own children through here.
        let mut from = 0;
        while let Some(child) = self.notes.next_child(note, from) {
            from = child.slot() + 1;
            if !self.queue.push(self.now, Work::ParentUp(child)) {
                self.stats.events_refused += 1;
                self.release(child);
            }
        }
    }
    fn choke(&mut self, pattern: HostPattern) {
        let fade = self.fade_frames();
        let mut hits = std::mem::take(&mut self.hits);
        self.notes.matching(pattern, &mut hits);
        self.fade_notes(
            &hits,
            fade,
            kontra_voice::FadeTarget::End,
            kontra_voice::FadeCurve::Linear,
        );
        self.hits = hits;
    }
    fn expression(&mut self, pattern: HostPattern, expression: NoteExpression) {
        let mut hits = std::mem::take(&mut self.hits);
        self.notes.matching(pattern, &mut hits);
        for &note in &hits {
            let Some(n) = self.notes.get_mut(note) else {
                continue;
            };
            match expression {
                NoteExpression::Tune(semitones) => n.expression_tune = semitones,
                NoteExpression::Gain(g) => n.expression_gain = g as f32,
                NoteExpression::Pan(p) => n.expression_pan = p as f32,
                NoteExpression::Vibrato(v) => n.expression_vibrato = Some(v as f32),
                NoteExpression::Expression(e) => n.expression_expression = Some(e as f32),
                NoteExpression::Pressure(p) => n.expression_pressure = Some(p as f32),
                NoteExpression::Brightness(b) => n.expression_brightness = Some(b as f32),
            }
            self.refresh_note(note, None);
        }
        // A note's pressure is its key's polyphonic aftertouch to the
        // scripts: `on poly_at` hears it, as it hears an MPE controller's.
        let mut keys = 0u128;
        // Each key's channel and pressure before this change, for its relays.
        let mut before = [(0u8, 0u8); 128];
        let mut value = 0;
        if let NoteExpression::Pressure(p) = expression {
            value = (p.clamp(0.0, 1.0) * 127.0).round() as u8;
            for n in hits.iter().filter_map(|&note| self.notes.get(note)) {
                let k = usize::from(n.key);
                if let (Some(v), Some(b)) = (self.poly_at.get_mut(k), before.get_mut(k)) {
                    if keys & (1u128 << k) == 0 {
                        *b = (n.host.port_channel(), *v);
                    }
                    keys |= 1u128 << k;
                    *v = value;
                }
            }
            self.pressure_stops(&hits, keys, None, value);
        }
        // The scripts run with the hit list back in place: they use it.
        self.hits = hits;
        while keys != 0 {
            let key = keys.trailing_zeros() as u8;
            keys &= keys - 1;
            if let Some(&(channel, was)) = before.get(usize::from(key)) {
                self.pressure_relays(channel, key, was, value);
            }
            // A note's own expression is the host's: it stands either way.
            let _ = self.run_poly_at(key);
        }
    }
    fn per_note_cc(&mut self, pattern: HostPattern, registered: bool, index: u8, value: f32) {
        let mut hits = std::mem::take(&mut self.hits);
        self.notes.matching(pattern, &mut hits);
        for &note in &hits {
            let Some(n) = self.notes.get_mut(note) else {
                continue;
            };
            n.set_per_note_cc(registered, index, value);
            self.refresh_note(note, None);
        }
        self.hits = hits;
    }
}
#[cfg(test)]
extern crate self as kontra_engine;
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod regression_common;

#[cfg(test)]
mod release_regression {
    use super::*;
    use crate::regression_common::{RATE, cc, level, off, on, zone};
    use kontra_stream::{Store, StoreConfig};

    #[test]
    fn release_routes_only_replace_scales_for_envelopes_with_hits() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5)], 8);
        let env = ir::Breakpoints {
            start: 1.0,
            points: vec![
                ir::Breakpoint {
                    ms: 0.0,
                    level: 1.0,
                    curve: 0.0,
                },
                ir::Breakpoint {
                    ms: 100.0,
                    level: 0.0,
                    curve: 0.0,
                },
            ],
            sustain: Some(0),
            loop_from: None,
            stages: false,
        };
        plan.groups[0].envelopes = vec![env.clone(), env];
        plan.groups[0].mods = [ir::Source::Controller(1), ir::Source::Constant]
            .into_iter()
            .enumerate()
            .map(|(i, source)| ir::Mod {
                name: String::new(),
                slot: i as u16,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    source,
                    ir::ParamAddr::EnvelopeStage {
                        envelope: Some(i as u8),
                        stage: ir::EnvStage::Release,
                    },
                    1.0,
                )
                .law(ir::RouteLaw::Time(ir::TimeScale::Linear { power: 1 })),
            })
            .collect();
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut engine, &[cc(1, 64), on(60, 1.0)]);
        let i = engine.voices.iter().position(|s| s.note.is_some()).unwrap();
        let original = engine.voices[i].stretch[0].release;
        assert!((original - 64.0 / 127.0).abs() < 0.001);
        engine.groups[0].mods[0].bypass = true;
        level(&mut engine, &[off(60)]);
        assert!((engine.voices[i].stretch[0].release - original).abs() < 0.001);
        assert!((engine.voices[i].stretch[1].release - 1.0).abs() < 0.001);
    }

    #[test]
    fn sub_span_wait_spin_loop_coalesces_to_control_grid() {
        use kontra_vm::{Op, Program};
        // Coroutine that loops `wait(1)` indefinitely on a polling spin-loop.
        let program = Program {
            code: vec![Op::Int(1), Op::Wait, Op::Jump(0)],
            texts: Vec::new(),
            cells: 0,
            text_cells: 0,
            poly_cells: 0,
            max_depth: 1,
            max_stack: 4,
        };
        let script = ScriptPlan {
            executable: Executable::bytecode(program),
            callbacks: Callbacks {
                init: Some(0),
                ..Callbacks::default()
            },
            coroutines: 8,
            data: Vec::new(),
            text_data: Vec::new(),
            source_folder: None,
            library_folder: None,
            rc_folder: None,
            factory_folder: None,
            restore: Vec::new(),
            restore_texts: Vec::new(),
            controls: Controls::default(),
            module_pars: EnginePars::default(),
            view: None,
            reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
            reverb_networks: Vec::new(),
            lfo_units: Vec::new(),
            warp_modes: Vec::new(),
            mod_kinds: Vec::new(),
            knobs: Vec::new(),
            files: None,
            arrays: Vec::new(),
            hears_own_releases: true,
            held_release_ends_children: true,
            links: Vec::new(),
            midi_channel: None,
        };
        let mut plan = Plan::new(Vec::new(), 4);
        plan.scripts = vec![script];
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);

        let mut buf = vec![[0.0f32; 2]; 256];
        // After load-window warmup, steady-state 256-sample blocks must wake at
        // most once per MAX_SPAN (4 resumes/block) instead of 5,333/block.
        for _ in 0..4 {
            engine.process(&mut buf, &[]);
        }
        let before = engine.stats().script_resumes;
        for _ in 0..10 {
            engine.process(&mut buf, &[]);
        }
        let per_block = (engine.stats().script_resumes - before) / 10;
        assert!(
            per_block <= 4,
            "polling wait(1) spin-loop should coalesce to <= 4 resumes/256-blk, got {per_block}"
        );
    }

    #[test]
    fn initial_ccs_unlock_cc_gated_and_crossfaded_zones_without_midi_cc() {
        let frames = 4096usize;
        let bytes: Vec<u8> = (0..frames)
            .flat_map(|i| {
                let s = (std::f32::consts::TAU * 440.0 * i as f32 / RATE as f32).sin() * 0.5;
                let b = s.to_le_bytes();
                [b[0], b[1], b[2], b[3], b[0], b[1], b[2], b[3]]
            })
            .collect();
        let mem = Arc::new(kontra_stream::MemSource::new(
            crate::regression_common::STEREO_FMT,
            bytes,
        ));
        let make_inst = |initial_ccs: Vec<(u8, u8)>| ir::Instrument {
            name: "set_cc_gate".into(),
            samples: vec![ir::Sample {
                name: "tone".into(),
                file: std::path::PathBuf::from("tone.wav"),
                offset: 0,
                len: None,
                channels: 2,
                frames: frames as u64,
                rate: RATE,
                keystream: None,
                raw: None,
            }],
            groups: vec![ir::Group {
                start: vec![(
                    ir::Join::And,
                    ir::StartRule::Controller {
                        cc: 1,
                        range: 64..=127,
                    },
                )],
                zones: vec![ir::Zone {
                    id: 0,
                    sample: 0,
                    keys: 60..=60,
                    velocities: 1..=127,
                    velocity_fade: (0, 0),
                    key_fade: (0, 0),
                    crossfades: vec![ir::Crossfade {
                        control: ir::CrossfadeControl::Cc(1),
                        fade_in: Some((64, 127)),
                        fade_out: None,
                        law: ir::CrossfadeLaw::EqualPower,
                    }],
                    root: 60,
                    tune: 0.0,
                    volume_db: 0.0,
                    pan: 0.0,
                    start: 0,
                    end: frames as u64,
                    start_mod: 0,
                    loops: Vec::new(),
                    one_shot: false,
                    reverse: false,
                    mix: Vec::new(),
                    slot: 0,
                    envelopes: Vec::new(),
                }],
                ..ir::Group::DEFAULT
            }],
            initial_ccs,
            ..ir::Instrument::DEFAULT
        };

        // Without initial_ccs, CC1 starts at 0 so the CC1-gated + xfin_locc1 zone is silent.
        let (mut silent_eng, _s0) = crate::regression_common::build_prepared_engine(
            &make_inst(Vec::new()),
            &[Arc::clone(&mem)],
        );
        let silent_peak = level(&mut silent_eng, &[on(60, 1.0)]);
        assert_eq!(
            silent_peak,
            [0.0, 0.0],
            "without set_cc1=127, CC1-gated zone must be silent"
        );

        // With initial_ccs = [(1, 127)], note 60 sounds immediately with no MIDI CC1 sent.
        let (mut audible_eng, _s1) =
            crate::regression_common::build_prepared_engine(&make_inst(vec![(1, 127)]), &[mem]);
        assert_eq!(audible_eng.cc_values[0][1], 127);
        assert_eq!(audible_eng.cc_values[15][1], 127);
        assert_eq!(audible_eng.behaviour.cc(0, 1), 127);
        assert_eq!(audible_eng.behaviour.cc(15, 1), 127);
        let audible_peak = level(&mut audible_eng, &[on(60, 1.0)]);
        assert!(
            audible_peak[0] > 0.1 && audible_peak[1] > 0.1,
            "with initial_ccs=[(1, 127)], note must sound immediately without MIDI CC1 (peak={audible_peak:?})"
        );
    }
}
