//! Lock-free runtime swap channel between a running [`crate::LuaMachine`]
//! (on the audio thread) and the host's control thread (`Rack::tick`).
//!
//! All items are fixed-size `Copy` structs using [`kontra_vm::Text`] so
//! enqueueing requests and polling replies on the audio thread never allocates
//! on the Rust heap and never blocks.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use crossbeam_queue::ArrayQueue;
use kontra_vm::Text;

/// UVI MIDI controller routing flags (`enable_data_entry_as_cc`,
/// `enable_nrpn_as_cc`, `enable_rpn_as_cc`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MidiFlags {
    pub data_entry_as_cc: bool,
    pub nrpn_as_cc: bool,
    pub rpn_as_cc: bool,
}

impl MidiFlags {
    const BIT_DATA_ENTRY: u8 = 1 << 0;
    const BIT_NRPN: u8 = 1 << 1;
    const BIT_RPN: u8 = 1 << 2;
    const BIT_ACTIVE: u8 = 1 << 3;

    /// Packs the three boolean flags into bits `0..=2`.
    #[must_use]
    pub const fn to_bits(self) -> u8 {
        (if self.data_entry_as_cc {
            Self::BIT_DATA_ENTRY
        } else {
            0
        }) | (if self.nrpn_as_cc { Self::BIT_NRPN } else { 0 })
            | (if self.rpn_as_cc { Self::BIT_RPN } else { 0 })
    }

    /// Packs the flags together with the active-filter bit for `RackAudio`.
    #[must_use]
    pub const fn encode_active(self) -> u8 {
        self.to_bits() | Self::BIT_ACTIVE
    }

    /// Unpacks bits `0..=2` into [`Self`].
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self {
            data_entry_as_cc: (bits & Self::BIT_DATA_ENTRY) != 0,
            nrpn_as_cc: (bits & Self::BIT_NRPN) != 0,
            rpn_as_cc: (bits & Self::BIT_RPN) != 0,
        }
    }

    /// Decodes an active-bit-tagged `u8`; returns `None` when no UVI Lua filter is active.
    #[must_use]
    pub const fn decode_active(bits: u8) -> Option<Self> {
        if (bits & Self::BIT_ACTIVE) != 0 {
            Some(Self::from_bits(bits))
        } else {
            None
        }
    }

    /// Whether MIDI CC `cc` is forwarded as a plain CC under these flags.
    #[must_use]
    pub const fn allows_cc(self, cc: u8) -> bool {
        match cc {
            6 | 38 => self.data_entry_as_cc,
            98 | 99 => self.nrpn_as_cc,
            100 | 101 => self.rpn_as_cc,
            _ => true,
        }
    }
}

/// Ring capacity for runtime swap requests and replies: sized well above a
/// full 4-layer Augmented Orchestra swap burst (~7,000 oscillators) so zero
/// requests drop even when all four layers reload simultaneously.
pub const RUNTIME_RING_CAP: usize = 16_384;

/// Maximum inline WAV cue/slice start offsets returned in one [`RuntimeReply`].
pub const MAX_INLINE_SLICES: usize = 128;

/// Declares a compact `#[repr(u8)]` parameter enum with `const fn from_code`.
macro_rules! code_enum {
    ($(#[$meta:meta])* pub enum $name:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum $name {
            $($variant,)+
        }

        impl $name {
            /// Decodes a compact integer code passed from `prelude.lua`.
            #[must_use]
            pub const fn from_code(code: u8) -> Option<Self> {
                match code {
                    $(x if x == Self::$variant as u8 => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

code_enum! {
    /// Oscillator parameter written via `Element:setParameter` at runtime.
    pub enum OscParamKind {
        BaseNote,
        CoarseTune,
        FineTune,
        Pitch,
        Gain,
        Reverse,
        SampleStart,
        LoopStart,
        LoopEnd,
        Bypass,
        LoopCrossfade,
        NoteTracking,
        StartOffset,
        SampleEnd,
        LoopMode,
        Mute,
        Pan,
    }
}

code_enum! {
    /// Keygroup parameter written via `Element:setParameter` at runtime.
    pub enum KeygroupParamKind {
        LowKey,
        HighKey,
        LowVelocity,
        HighVelocity,
        Tune,
        CoarseTune,
        FineTune,
        Gain,
        Pan,
        Polyphony,
        ExclusiveGroup,
        TriggerRule,
        Mute,
        Bypass,
        Mode,
        Drive,
        Morph,
        Freq,
        DelayTime,
        Width,
        DampingLow,
        DampingHigh,
        NormalizePower,
        Gain11,
        Gain12,
        Gain21,
        Gain22,
    }
}

/// Element whose insert effect chain is mutated by `insertEffect`/`removeEffect`/`moveEffect`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectTarget {
    Keygroup(u32),
    Bus(u32),
    Program,
}

impl EffectTarget {
    #[must_use]
    pub const fn from_parts(kind: u8, index: u32) -> Option<Self> {
        match kind {
            0 => Some(Self::Keygroup(index)),
            1 => Some(Self::Bus(index)),
            2 => Some(Self::Program),
            _ => None,
        }
    }
}

/// Dynamic insert chain operation emitted by a Lua script.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum EffectOp {
    Insert { index: u16, effect_type: Text },
    Remove { index: u16 },
    Move { from: u16, to: u16 },
}

/// One off-audio-thread runtime mutation requested by a UVI Lua script.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum RuntimeRequest {
    LoadSample {
        id: u32,
        group: u32,
        slot: u16,
        path: Text,
        root: Option<u8>,
        sample_start: Option<u64>,
        reverse: Option<bool>,
        coarse_tune: Option<f32>,
        fine_tune: Option<f32>,
        gain: Option<f32>,
    },
    LoadMapping {
        id: u32,
        group: u32,
        slot: u16,
        path: Text,
    },
    OscParam {
        group: u32,
        slot: u16,
        param: OscParamKind,
        value: f64,
    },
    KeygroupParam {
        group: u32,
        param: KeygroupParamKind,
        value: f64,
    },
    PlaybackOptions {
        id: u32,
        group: u32,
        slot: u16,
        sample_start: Option<u64>,
        loop_start: Option<u64>,
        loop_end: Option<u64>,
        loop_mode: Option<u8>,
        reverse: Option<bool>,
    },
    EffectChain {
        target: EffectTarget,
        op: EffectOp,
    },
    EffectParam {
        target: EffectTarget,
        slot: u16,
        name: Text,
        value: f64,
    },
    /// Cancels a pending async swap task by request ID so the host drops it.
    CancelTask {
        id: u32,
    },
}

/// Completion reply pushed by the control thread after the updated `Plan` or
/// effect mutation has been dispatched to the audio thread.
#[derive(Clone, Copy, Debug)]
pub struct RuntimeReply {
    pub id: u32,
    pub ok: bool,
    pub frames: u64,
    pub sample_rate: u32,
    pub num_zones: u16,
    pub num_slices: u16,
    pub slice_starts: [u32; MAX_INLINE_SLICES],
}

impl RuntimeReply {
    /// Constructs a simple completion reply with no slice markers.
    #[must_use]
    pub const fn simple(id: u32, ok: bool, frames: u64, sample_rate: u32, num_zones: u16) -> Self {
        Self {
            id,
            ok,
            frames,
            sample_rate,
            num_zones,
            num_slices: 0,
            slice_starts: [0; MAX_INLINE_SLICES],
        }
    }
}

/// Bidirectional lock-free channel connecting a [`crate::LuaMachine`] on the
/// audio thread to the host control thread (`Rack`).
pub struct RuntimeChannel {
    connected: AtomicBool,
    wants_midi_in: AtomicBool,
    midi_flags: AtomicU8,
    midi_flags_sink: OnceLock<Arc<AtomicU8>>,
    direct_midi_flags: AtomicBool,
    sample_rate: AtomicU32,
    next_id: AtomicU32,
    requests: ArrayQueue<RuntimeRequest>,
    replies: ArrayQueue<RuntimeReply>,
}

impl std::fmt::Debug for RuntimeChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeChannel")
            .field("connected", &self.is_connected())
            .field("midi_flags", &self.midi_flags())
            .field("sample_rate", &self.sample_rate())
            .finish()
    }
}

impl RuntimeChannel {
    /// Allocates a new disconnected channel (off the audio thread).
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            connected: AtomicBool::new(false),
            wants_midi_in: AtomicBool::new(false),
            midi_flags: AtomicU8::new(0),
            midi_flags_sink: OnceLock::new(),
            direct_midi_flags: AtomicBool::new(false),
            sample_rate: AtomicU32::new(0),
            next_id: AtomicU32::new(1),
            requests: ArrayQueue::new(RUNTIME_RING_CAP),
            replies: ArrayQueue::new(RUNTIME_RING_CAP),
        })
    }

    /// Publishes the latest UVI Lua [`MidiFlags`] snapshot (RT-safe, wait-free).
    pub fn set_midi_flags(&self, flags: MidiFlags) {
        self.midi_flags.store(flags.to_bits(), Ordering::Release);
        if self.direct_midi_flags.load(Ordering::Acquire)
            && let Some(sink) = self.midi_flags_sink.get()
        {
            sink.store(flags.encode_active(), Ordering::Release);
        }
    }

    /// Latest UVI Lua [`MidiFlags`] snapshot (RT-safe, wait-free).
    #[must_use]
    pub fn midi_flags(&self) -> MidiFlags {
        MidiFlags::from_bits(self.midi_flags.load(Ordering::Acquire))
    }

    /// Binds a host `RackAudio` per-part atomic sink so audio-thread Lua updates
    /// to `__midi_flags` become visible on the next block with zero control-thread lag.
    pub fn attach_midi_flags_sink(&self, sink: Arc<AtomicU8>) {
        let bits = self.midi_flags().encode_active();
        sink.store(bits, Ordering::Release);
        let _ = self.midi_flags_sink.set(sink);
        self.direct_midi_flags.store(true, Ordering::Release);
    }

    /// Multi-script parts publish a combined flag mask on the control thread.
    pub fn detach_midi_flags_sink(&self) {
        self.direct_midi_flags.store(false, Ordering::Release);
    }

    /// Records whether this Lua script defines `onProgramChange` / `onEvent` (`midi_in`).
    pub fn set_wants_midi_in(&self, wants: bool) {
        self.wants_midi_in.store(wants, Ordering::Release);
    }

    /// Whether this Lua script expects raw `midi_in` dispatch (`onProgramChange` / `onEvent`).
    #[must_use]
    pub fn wants_midi_in(&self) -> bool {
        self.wants_midi_in.load(Ordering::Acquire)
    }

    /// Publishes the engine's live sample rate (Hz) so `getSamplingRate()` reads it dynamically.
    pub fn set_sample_rate(&self, rate: u32) {
        if rate > 0 {
            self.sample_rate.store(rate, Ordering::Release);
        }
    }

    /// Latest engine sample rate (Hz), or `0` if unset.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate.load(Ordering::Acquire)
    }

    /// Marks the control-thread handler live (called after `Engine::new`
    /// finishes `onInit` and the engine is installed in a `Rack`).
    pub fn connect(&self) {
        self.connected.store(true, Ordering::Release);
    }

    /// Marks the control-thread handler disconnected.
    pub fn disconnect(&self) {
        self.detach_midi_flags_sink();
        self.connected.store(false, Ordering::Release);
    }

    /// Whether a live host control thread is draining requests on this channel.
    #[must_use]
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Acquire)
    }

    /// Allocates a monotonic non-zero request ID (RT-safe).
    #[must_use]
    pub fn alloc_id(&self) -> u32 {
        match self.next_id.fetch_add(1, Ordering::Relaxed) {
            0 => self.next_id.fetch_add(1, Ordering::Relaxed),
            id => id,
        }
    }

    /// Enqueues a request from the audio thread. Returns `false` if full.
    #[must_use]
    pub fn push_request(&self, req: RuntimeRequest) -> bool {
        self.requests.push(req).is_ok()
    }

    /// Drains the oldest pending request on the control thread.
    #[must_use]
    pub fn pop_request(&self) -> Option<RuntimeRequest> {
        self.requests.pop()
    }

    /// Pushes a completion reply from the control thread. Returns `false` if full.
    ///
    /// Note: `reply.sample_rate` is the decoded audio file's sample rate, NOT the
    /// host engine's sample rate — it must never overwrite `self.sample_rate`, which
    /// is published exclusively by [`Self::set_sample_rate`].
    #[must_use]
    pub fn push_reply(&self, reply: RuntimeReply) -> bool {
        self.replies.push(reply).is_ok()
    }

    /// Polls the oldest completion reply on the audio thread.
    #[must_use]
    pub fn pop_reply(&self) -> Option<RuntimeReply> {
        self.replies.pop()
    }
}
