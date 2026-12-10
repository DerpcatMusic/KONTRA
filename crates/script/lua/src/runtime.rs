//! Lock-free runtime swap channel between a running [`crate::LuaMachine`]
//! (on the audio thread) and the host's control thread (`Rack::tick`).
//!
//! All items are fixed-size `Copy` structs using [`kontra_vm::Text`] so
//! enqueueing requests and polling replies on the audio thread never allocates
//! on the Rust heap and never blocks.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crossbeam_queue::ArrayQueue;
use kontra_vm::Text;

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
    sample_rate: AtomicU32,
    next_id: AtomicU32,
    requests: ArrayQueue<RuntimeRequest>,
    replies: ArrayQueue<RuntimeReply>,
}

impl std::fmt::Debug for RuntimeChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeChannel")
            .field("connected", &self.is_connected())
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
            sample_rate: AtomicU32::new(0),
            next_id: AtomicU32::new(1),
            requests: ArrayQueue::new(RUNTIME_RING_CAP),
            replies: ArrayQueue::new(RUNTIME_RING_CAP),
        })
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
