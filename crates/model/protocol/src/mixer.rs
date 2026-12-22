//! Format-neutral mixer model derived from a loaded instrument's IR buses and
//! effect racks, shared between `kontra-host`, `kontra-plugin`, and `kontra-ui`.
//!
//! Kept strictly decoupled from `kontra-ir` and `kontra-engine` so UI and host
//! share one orthogonal contract without format branches.

use serde::{Deserialize, Serialize};

/// Role of a strip within a patch's internal mixer, derived purely from IR
/// topology (never from a source format).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StripKind {
    /// IR bus 0 (main instrument sum).
    Main,
    /// An instrument bus receiving voices or group outputs.
    #[default]
    Bus,
    /// An aux / return bus fed by sends from earlier buses.
    Aux,
    /// An instrument-level effect rack (Inserts, Sends, or Main rack) that is
    /// not itself a bus strip.
    Rack,
}

/// Which effect rack a strip's insert slots belong to (mirrors `ir::RackAt`
/// without coupling `kontra-protocol` to `kontra-ir`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MixerRack {
    Inserts,
    Sends,
    Main,
    Bus(u16),
    /// The effect chain IR group `n`'s voices run before they reach their bus.
    Group(u32),
}

/// One reflected DSP parameter of an insert effect for the compact mixer FX UI.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FxParam {
    /// Stable parameter index within the effect kind.
    pub id: u16,
    /// Short knob label (`Cutoff`, `Threshold`, `Decay`, ...).
    pub name: String,
    /// Normalized knob position `0.0..=1.0`.
    pub norm: f32,
    /// Default normalized knob position for double-click reset.
    pub default_norm: f32,
    /// Formatted physical readout (`1.20 kHz`, `-14.0 dB`, `4.0:1`, `45%`).
    pub display: String,
}

/// One insert slot on a mixer strip (occupied or empty).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InsertSlot {
    /// 0-based slot index within its rack.
    pub slot: u8,
    /// Human-readable effect name (empty when the slot is vacant).
    pub name: String,
    /// True when the slot holds no effect.
    pub empty: bool,
    /// True when the effect is bypassed.
    pub bypassed: bool,
    /// The rack the slot is in when it is not the strip's own
    /// ([`MixerStrip::rack`]): a group chain feeding the strip's bus.
    pub rack: Option<MixerRack>,
    /// What runs it when it is not the strip's own rack (the group's name).
    pub from: String,
    /// Reflected live parameters for the compact mixer FX knob UI.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<FxParam>,
}

/// How a send routes signal from a strip (supports both IR send mechanisms
/// neutrally: bus-to-bus `ir::Bus::sends` and instrument send-effect taps).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SendTarget {
    /// Index into `ir::Bus::sends` (`Scope::Bus(bus)`, `ParamAddr::BusSend { send }`).
    BusSend { send: u8, dest_bus: u16 },
    /// Tap into instrument send slot `send_slot` via an `EffectKind::Sends`
    /// insert at `insert_slot`.
    InstrumentSend { insert_slot: u8, send_slot: u8 },
}

/// One send tap on a mixer strip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MixerSend {
    pub target: SendTarget,
    /// Display name of the destination bus or send effect.
    pub name: String,
    /// Send level in dB (`-60.0..=12.0`; linear gain `0.0` maps to `-60.0`).
    pub level_db: f32,
    pub post_fader: bool,
}

/// Channel processing width for a mixer strip or console channel.
/// VST3/CLAP host bus layouts remain fixed stereo pairs; Mono collapses
/// `0.5 * (L + R)` before FX/fader/balance and renders a single-bar meter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChannelMode {
    #[default]
    Stereo,
    Mono,
}

/// One channel strip inside a patch's [`MixerModel`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MixerStrip {
    /// Display name from the IR bus (or rack label).
    pub name: String,
    pub kind: StripKind,
    /// 0-based IR/plan bus index when this strip corresponds to an `ir::Bus`.
    /// Uses the same index space as `Scope::Bus(bus)` and `Meters::buses`.
    pub bus: Option<u16>,
    /// Which effect rack [`Self::inserts`] belongs to, if any.
    pub rack: Option<MixerRack>,
    /// Meter bus index in `Meters::buses[part]` (`Some(b)` for `b < BUSES`,
    /// read at `app::Part::level[1 + b]`; `None` past the `BUSES` cap).
    pub meter_bus: Option<u8>,
    /// Fader level in dB (`-60.0..=12.0`).
    pub volume_db: f32,
    /// Stereo balance `-1.0..=1.0`.
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    /// Destination stereo output pair (0 = instrument main / automatic, 1..=16 = stem).
    pub output: u8,
    /// Whether this bus sums to the instrument's main/stem output (false for send-only buses).
    #[serde(default)]
    pub to_main: bool,
    /// Stereo or mono-collapsed processing mode.
    #[serde(default)]
    pub mode: ChannelMode,
    /// Every effect unit on this strip's audio: its own rack's slots, then
    /// those of each group chain feeding its bus.
    pub inserts: Vec<InsertSlot>,
    /// Outgoing sends from this strip.
    pub sends: Vec<MixerSend>,
    /// Non-empty when the engine cannot address this strip (an inserts-only
    /// rack strip): rendered read-only with this reason. A bus past the
    /// `BUSES` meter cap stays editable; it only has no meter.
    pub read_only_reason: Option<String>,
}

/// A part's complete internal mixer derived from its loaded IR / `Plan`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MixerModel {
    pub strips: Vec<MixerStrip>,
    /// What an insert slot can be replaced with: one default unit per IR
    /// effect kind, the same list for every patch.
    pub kinds: Vec<SlotChoice>,
    /// Stems a bus's output menu offers (0 the main, then `+1`...): none
    /// when the patch's own audio graph routes its buses.
    #[serde(default)]
    pub stems: u8,
}

/// One effect type an insert slot can become.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotChoice {
    /// Index into [`MixerModel::kinds`]' source list.
    pub ty: u16,
    pub name: String,
    /// The type that empties the slot (remove).
    pub empty: bool,
}

/// A live edit of one insert slot, as the mixer sends it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum SlotEdit {
    Bypass(bool),
    /// Linear level of send `send` on a send-levels slot.
    Send {
        send: u8,
        level: f32,
    },
    /// Normalized knob parameter write (`0.0..=1.0`) on an insert effect.
    Param {
        param: u16,
        norm: f32,
    },
}

/// Where a rack-level mixer channel sends its post-FX, post-fader stereo audio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChannelRoute {
    /// Route to the channel's hardware/DAW stereo pair (`st.(index + 1)`).
    /// When the host only activates stereo (`st.1`), channels past the active
    /// output mask automatically fold into Master before Master FX.
    #[default]
    Direct,
    /// Sum post-fader, post-FX into the Master bus (and through Master FX).
    Master,
}

/// Identifies a rack-level console strip (`Channel(0..16)` or `Master`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConsoleTarget {
    Channel(u8),
    Master,
}

/// One rack-level stereo mixer channel strip (`Ch 1`..`Ch 16` or `Master`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConsoleChannel {
    /// 0-based channel index (`0..16`); ignored for the Master strip.
    pub index: u8,
    /// Display name (`Ch 1`, `Drums`, `Master`, ...).
    pub name: String,
    /// Whether this channel strip is visible in the docked console.
    pub visible: bool,
    /// Fader level in dB (`-60.0..=12.0`).
    pub volume_db: f32,
    /// Stereo balance `-1.0..=1.0`.
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    /// Output routing (`Master` vs `Direct` to `st.(index + 1)`).
    pub route: ChannelRoute,
    /// Stereo or mono-collapsed processing mode.
    #[serde(default)]
    pub mode: ChannelMode,
    /// Insert FX slots (occupied slots + trailing empty slot when under 8).
    pub inserts: Vec<InsertSlot>,
}

impl Default for ConsoleChannel {
    fn default() -> Self {
        Self {
            index: 0,
            name: String::new(),
            visible: false,
            volume_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            route: ChannelRoute::Direct,
            mode: ChannelMode::Stereo,
            inserts: Vec::new(),
        }
    }
}

/// Complete rack-level console snapshot published from `kontra-host` to `kontra-ui`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ConsoleMixer {
    pub channels: Vec<ConsoleChannel>,
    pub master: ConsoleChannel,
    /// Neutral effect choices available on any channel or Master insert slot.
    pub kinds: Vec<SlotChoice>,
}

impl MixerModel {
    /// True when the patch has internal strips worth exposing in the mixer.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.strips.is_empty()
    }

    /// Number of strips in the patch mixer.
    #[must_use]
    pub fn len(&self) -> usize {
        self.strips.len()
    }
}
