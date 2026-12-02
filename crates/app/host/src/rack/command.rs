//! What the control thread asks of the audio thread ([`Command`]).

use kontra_engine::{Engine, Event, Prepared, ir};
use kontra_ui_model::UiModifiers;

use super::{Hold, MacroTarget, Mix, requests};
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
    /// Toggle play-only-for-note-length (forced 0-release) on one part.
    NoteLength {
        part: usize,
        generation: u64,
        on: bool,
    },
}

pub struct Recalling {
    pub part: usize,
    pub generation: u64,
    pub saved: Box<[kontra_engine::Saved]>,
    pub engine: Option<Box<Engine>>,
}
