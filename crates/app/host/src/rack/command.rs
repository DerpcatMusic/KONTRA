//! What the control thread asks of the audio thread ([`Command`]).

use kontra_engine::{Engine, Event, Prepared, ir};
use kontra_ui_model::UiModifiers;

use super::{CcRoute, Hold, MacroTarget, Mix, OUTPUTS, requests};
use crate::persist::Capture;

/// What the control thread asks of the audio thread.
pub enum Command {
    Install {
        part: usize,
        engine: Box<Engine>,
        mix: Mix,
        generation: u64,
    },
    Zones {
        part: usize,
        generation: u64,
        swap: Box<requests::ZoneSwap>,
    },
    Unpurged {
        part: usize,
        generation: u64,
        unpurge: kontra_engine::Unpurge,
        took: bool,
    },
    Effect {
        part: usize,
        generation: u64,
        unit: Box<Option<Prepared>>,
    },
    Remove {
        part: usize,
        generation: u64,
    },
    Multi(Option<Box<Engine>>),
    Macro {
        n: usize,
        target: Option<MacroTarget>,
    },
    Mix {
        part: usize,
        generation: u64,
        mix: Mix,
    },
    Master(f32),
    Tempo(f32),
    Panic,
    Play(Event),
    PlayPart(usize, Event),
    Hold {
        part: usize,
        generation: u64,
        hold: Hold,
    },
    Capture(Box<Capture>),
    Recall(Box<Recalling>),
    File {
        part: usize,
        generation: u64,
        reply: Box<kontra_engine::files::FileReply>,
    },
    Look(Box<crate::view::LookFrame>),
    Control {
        part: usize,
        generation: u64,
        ui_seq: u64,
        slot: u8,
        id: i32,
        cell: u32,
        value: i64,
        keys: UiModifiers,
        continuous: bool,
        /// KSP `$NI_MOUSE_EVENT_TYPE` for a `ui_xy` callback (0 otherwise).
        mouse: u8,
    },
    ControlText {
        part: usize,
        generation: u64,
        ui_seq: u64,
        slot: u8,
        id: i32,
        cell: Option<u32>,
        text: Box<kontra_engine::Text>,
    },
    DropItem {
        part: usize,
        generation: u64,
        kind: u8,
        first: bool,
        text: Box<kontra_engine::Text>,
    },
    ControlDrop {
        part: usize,
        generation: u64,
        slot: u8,
        id: i32,
        drop: bool,
        over: bool,
    },
    Widget {
        part: usize,
        generation: u64,
        ui_seq: u64,
        slot: u8,
        n: u32,
        value: f64,
        cell: Option<u32>,
        continuous: bool,
        /// KSP `$NI_MOUSE_EVENT_TYPE` for a `ui_xy` event (0 for non-mouse moves).
        mouse: u8,
    },
    Sound {
        part: usize,
        generation: u64,
        group: usize,
        envelope: kontra_engine::Ahdsr,
        insert: Box<Option<(usize, ir::Effect)>>,
    },
    SetParam {
        part: usize,
        generation: u64,
        ui_seq: u64,
        scope: ir::Scope,
        addr: ir::ParamAddr,
        value: f32,
    },
    /// Sets a program macro modulation channel (`ir::Source::Macro(macro_id)`) directly
    /// from a script-free macro-page control.
    SetMacro {
        part: usize,
        generation: u64,
        ui_seq: u64,
        macro_id: u16,
        value: f32,
    },
    /// A mixer's in-place edit of slot `slot` of `at`: no script, no swap.
    SlotEdit {
        part: usize,
        generation: u64,
        ui_seq: u64,
        at: ir::RackAt,
        slot: u8,
        edit: kontra_protocol::mixer::SlotEdit,
    },
    /// Host-resolved effective mute for one IR bus (`muted || (any_solo && !solo)`).
    BusMute {
        part: usize,
        generation: u64,
        ui_seq: u64,
        bus: usize,
        muted: bool,
    },
    /// Live mono-sum toggle (`0.5 * (L + R)` pre-rack) for one IR bus.
    BusMono {
        part: usize,
        generation: u64,
        ui_seq: u64,
        bus: usize,
        mono: bool,
    },
    /// Toggle play-only-for-note-length (forced 0-release) on one part.
    NoteLength {
        part: usize,
        generation: u64,
        on: bool,
    },
    /// Real-time parameter edit from the unified Editor Mode (zero allocs).
    LiveEdit {
        part: usize,
        generation: u64,
        edit: kontra_engine::edit::LiveEdit,
    },
    /// Pre-allocated live readback frame sent to audio thread to fill and return.
    ReadEdit(Box<kontra_engine::edit::EditFrame>),
    /// Per-output-pair linear gain trims from a loaded `.nkm` output configuration.
    OutputGains([f32; OUTPUTS]),
    /// Optional 64-entry MIDI port/channel remap table (`0..64 -> 0..64`) from a loaded `.nkm`.
    MidiPorts(Option<[u8; 64]>),
    /// Updates one RT-safe MIDI CC Learn route slot on the audio thread.
    CcRoute {
        idx: usize,
        route: Option<CcRoute>,
    },
    /// Clears all RT-safe MIDI CC Learn routes on the audio thread.
    ClearCcRoutes,
    /// Atomic structural swap of one group's live state (mod routes / inserts).
    SwapGroup(Box<GroupSwap>),
    /// Atomic structural swap of one recompiled script slot VM + updated Plan.
    SwapScript(Box<ScriptSwap>),
    /// Updates one rack mixer channel's smoothed gain, pan, mute/solo silence, route, and mode.
    ConsoleMix {
        channel: u8,
        gain: f32,
        pan: f32,
        silent: bool,
        route: kontra_protocol::mixer::ChannelRoute,
        mode: kontra_protocol::mixer::ChannelMode,
    },
    /// Swaps the insert FX rack on a rack mixer channel or Master (old rack retired off-thread).
    ConsoleFxSwap {
        target: kontra_protocol::mixer::ConsoleTarget,
        rack: Option<Box<kontra_engine::EffectRack>>,
    },
    /// Toggles bypass on one insert slot of a rack mixer channel or Master (zero alloc).
    ConsoleFxBypass {
        target: kontra_protocol::mixer::ConsoleTarget,
        slot: u8,
        bypassed: bool,
    },
    /// Writes a normalized parameter value (`0..=1`) to one insert slot of a mixer channel or Master (zero alloc).
    ConsoleFxParam {
        target: kontra_protocol::mixer::ConsoleTarget,
        slot: u8,
        param: u16,
        norm: f32,
    },
    /// Bitmask of host-active stereo output pairs (`bit i` = `st.(i+1)` active).
    /// Channels targeting an inactive output pair fold cleanly into Master.
    ActiveOutputs(u16),
}

pub struct GroupSwap {
    pub part: usize,
    pub generation: u64,
    pub group: usize,
    pub replacement: Option<Box<kontra_engine::Group>>,
}

pub struct ScriptSwap {
    pub part: usize,
    pub generation: u64,
    pub slot: u8,
    pub plan: std::sync::Arc<kontra_engine::Plan>,
    pub vm: Option<kontra_engine::Vm>,
}

pub struct Recalling {
    pub part: usize,
    pub generation: u64,
    pub saved: Box<[kontra_engine::Saved]>,
    pub engine: Option<Box<Engine>>,
}
