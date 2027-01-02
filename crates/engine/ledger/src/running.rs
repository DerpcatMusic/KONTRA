//! The script callback being run, preserved across its waits by typed
//! [`CallbackContext`].

use crate::NoteRef;

macro_rules! define_callbacks {
    (@pat $Variant:ident) => { Self::$Variant };
    (@pat $Variant:ident { $($rest:tt)* }) => { Self::$Variant { .. } };
    (
        $( $Variant:ident $( { $( $field:ident : $ty:ty ),* $(,)? } )? => $cb_type:expr ),* $(,)?
    ) => {
        /// The script callback kind.
        ///
        /// Every variant maps to the callback-type number scripts read via
        /// [`Kind::callback_type`]. Wait resumption preserves the original [`Kind`] and
        /// typed [`CallbackContext`] on the coroutine frame rather than degrading to a
        /// synthetic resumed kind.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Kind {
            $( $Variant, )*
        }

        impl Kind {
            /// The measured callback-type number scripts read (probes/callback_constants.lua).
            #[must_use]
            pub const fn callback_type(self) -> u8 {
                match self {
                    $( Self::$Variant => $cb_type, )*
                }
            }
        }

        /// Typed callback identity and payload preserved across `wait(...)` on the
        /// coroutine frame.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum CallbackContext {
            $( $Variant $( { $( $field : $ty ),* } )?, )*
        }

        impl CallbackContext {
            /// The callback's [`Kind`].
            #[must_use]
            pub const fn kind(self) -> Kind {
                match self {
                    $( define_callbacks!(@pat $Variant $( { $( $field : $ty ),* } )?) => Kind::$Variant, )*
                }
            }

            /// The callback-type number for this context.
            #[must_use]
            pub const fn callback_type(self) -> u8 {
                self.kind().callback_type()
            }
        }
    };
}

define_callbacks! {
    Init => 5,
    PersistenceChanged => 14,
    Note { event: NoteRef } => 1,
    Release { event: NoteRef } => 2,
    Controller { cc: u8 } => 3,
    Rpn { address: u16, value: u16 } => 10,
    Nrpn { address: u16, value: u16 } => 11,
    PolyAt { key: u8 } => 4,
    NoteController { cc: u16, note: u8, value: i32 } => kontra_vm::midi::CB_NOTE_CONTROLLER,
    MidiIn { bytes: [u8; 4], id: i32 } => kontra_vm::midi::CB_MIDI_IN,
    Listener { signal: u8 } => 12,
    Pgs => 8,
    UiControl { id: i32 } => 6,
    UiControls { id: i32 } => 15,
    UiUpdate { id: i32 } => 7,
    AsyncComplete => 13,
}

/// Coroutine-frame metadata stored per active VM coroutine slot so `wait(...)`
/// resumes with the exact [`CallbackContext`] and callback ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallbackFrame {
    pub generation: u16,
    pub context: CallbackContext,
    pub callback_id: u32,
}

/// The callback currently executing on the engine and its immediate event
/// decisions.
#[derive(Clone, Copy, Debug)]
pub struct Running {
    pub context: Option<CallbackContext>,
    pub ignore_release: bool,
    pub ignore_controller: bool,
    /// The callback set the controller it runs for itself (or its key's
    /// polyphonic aftertouch): with `ignore_controller`, that value stands
    /// in for the one that arrived.
    pub set_own: bool,
    /// Unique per callback run (20-bit), kept across waits.
    pub callback_id: u32,
    /// The script slot running it.
    pub slot: u8,
    /// Dedicated non-note group-mask row for this coroutine (`usize::MAX` falls back).
    pub mask_slot: usize,
}

/// Marks a non-note payload in the low bits of the VM `u64` context so
/// polyphonic-variable lookup (`take_poly`) never collides with note event IDs.
const NON_EVENT_BIT: u32 = 1 << 31;

impl Running {
    pub const IDLE: Self = Self {
        context: None,
        ignore_release: false,
        ignore_controller: false,
        set_own: false,
        callback_id: 0,
        slot: 0,
        mask_slot: usize::MAX,
    };

    /// The script slot, and whether one of its callbacks runs.
    #[must_use]
    pub const fn caller(&self) -> (u8, bool) {
        (self.slot, self.context.is_some())
    }

    #[must_use]
    pub const fn new(context: CallbackContext) -> Self {
        Self {
            context: Some(context),
            ..Self::IDLE
        }
    }

    /// Reconstructs the running state when resuming a suspended coroutine frame.
    #[must_use]
    pub const fn from_frame(slot: u8, frame: CallbackFrame) -> Self {
        Self {
            context: Some(frame.context),
            callback_id: frame.callback_id,
            slot,
            ..Self::IDLE
        }
    }

    /// Extracts the 20-bit callback ID encoded in a VM `u64` context.
    #[must_use]
    pub const fn callback_id_of(vm_context: u64) -> u32 {
        ((vm_context >> 40) as u32) & 0xF_FFFF
    }

    #[must_use]
    pub const fn kind(&self) -> Option<Kind> {
        match self.context {
            Some(c) => Some(c.kind()),
            None => None,
        }
    }

    #[must_use]
    pub fn is(&self, kind: Kind) -> bool {
        self.kind() == Some(kind)
    }

    #[must_use]
    pub const fn callback_type(&self) -> u8 {
        match self.context {
            Some(c) => c.callback_type(),
            None => 0,
        }
    }

    #[must_use]
    pub const fn event(&self) -> Option<NoteRef> {
        match self.context {
            Some(CallbackContext::Note { event } | CallbackContext::Release { event }) => {
                Some(event)
            }
            _ => None,
        }
    }

    #[must_use]
    pub const fn controller(&self) -> u8 {
        match self.context {
            Some(CallbackContext::Controller { cc }) => cc,
            Some(CallbackContext::NoteController { cc, .. }) => cc as u8,
            Some(CallbackContext::PolyAt { key }) => key,
            _ => 0,
        }
    }

    #[must_use]
    pub const fn ui(&self) -> i32 {
        match self.context {
            Some(
                CallbackContext::UiControl { id }
                | CallbackContext::UiControls { id }
                | CallbackContext::UiUpdate { id },
            ) => id,
            _ => 0,
        }
    }

    #[must_use]
    pub const fn signal(&self) -> u8 {
        match self.context {
            Some(CallbackContext::Listener { signal }) => signal,
            _ => 0,
        }
    }

    #[must_use]
    pub const fn midi(&self) -> [u8; 4] {
        match self.context {
            Some(CallbackContext::MidiIn { bytes, .. }) => bytes,
            _ => [0; 4],
        }
    }

    pub fn midi_mut(&mut self) -> Option<&mut [u8; 4]> {
        match &mut self.context {
            Some(CallbackContext::MidiIn { bytes, .. }) => Some(bytes),
            _ => None,
        }
    }

    /// The active MIDI-queue event id while `on midi_in` runs.
    #[must_use]
    pub const fn midi_id(&self) -> Option<i32> {
        match self.context {
            Some(CallbackContext::MidiIn { id, .. }) => Some(id),
            _ => None,
        }
    }

    #[must_use]
    pub const fn note_controller(&self) -> Option<(u16, u8, i32)> {
        match self.context {
            Some(CallbackContext::NoteController { cc, note, value }) => Some((cc, note, value)),
            _ => None,
        }
    }

    #[must_use]
    pub const fn rpn(&self) -> Option<(u16, u16)> {
        match self.context {
            Some(
                CallbackContext::Rpn { address, value } | CallbackContext::Nrpn { address, value },
            ) => Some((address, value)),
            _ => None,
        }
    }

    /// Compact `u64` tag passed to `kontra_vm` so polyphonic variable lookup
    /// (`take_poly`), `has_callback`, and `stop_wait` keep their zero-alloc
    /// `u64` ABI while full typed payload lives in [`CallbackFrame`].
    #[must_use]
    pub fn vm_context(&self) -> u64 {
        let low = match self.event() {
            Some(n) => n.event_id() as u32,
            None => (self.callback_id & 0xF_FFFF) | NON_EVENT_BIT,
        };
        u64::from(low)
            | u64::from(self.callback_type()) << 32
            | u64::from(self.callback_id & 0xF_FFFF) << 40
            | u64::from(self.signal() & 0xF) << 60
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persistence_changed_reports_cb_type_14() {
        let r = Running::new(CallbackContext::PersistenceChanged);
        assert_eq!(r.kind(), Some(Kind::PersistenceChanged));
        assert_eq!(r.callback_type(), 14);
    }

    #[test]
    fn every_callback_context_round_trips_through_callback_frame() {
        let note = NoteRef::from_event_id(0x0003_0002).unwrap();
        let cases = [
            CallbackContext::Init,
            CallbackContext::PersistenceChanged,
            CallbackContext::Note { event: note },
            CallbackContext::Release { event: note },
            CallbackContext::Controller { cc: 74 },
            CallbackContext::Rpn {
                address: 1,
                value: 8202,
            },
            CallbackContext::Nrpn {
                address: 133,
                value: 391,
            },
            CallbackContext::PolyAt { key: 61 },
            CallbackContext::NoteController {
                cc: 12,
                note: 64,
                value: -500_000,
            },
            CallbackContext::MidiIn {
                bytes: [0x90, 17, 60, 100],
                id: 7,
            },
            CallbackContext::Listener { signal: 3 },
            CallbackContext::Pgs,
            CallbackContext::UiControl { id: 77 },
            CallbackContext::UiControls { id: 78 },
            CallbackContext::UiUpdate { id: 79 },
            CallbackContext::AsyncComplete,
        ];
        for (i, ctx) in cases.into_iter().enumerate() {
            let mut run = Running::new(ctx);
            run.callback_id = (i as u32) + 1;
            run.slot = 2;
            let frame = CallbackFrame {
                generation: 9,
                context: ctx,
                callback_id: run.callback_id,
            };
            let resumed = Running::from_frame(run.slot, frame);
            assert_eq!(resumed.context, Some(ctx));
            assert_eq!(resumed.kind(), Some(ctx.kind()));
            assert_eq!(resumed.callback_type(), ctx.callback_type());
            assert_eq!(resumed.callback_id, run.callback_id);
            assert_eq!(Running::callback_id_of(run.vm_context()), run.callback_id);
        }
    }
}
