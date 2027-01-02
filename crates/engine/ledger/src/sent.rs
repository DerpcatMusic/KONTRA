//! The MIDI controllers a script's own controls set, as a project saves them.
//! A dial that only sends a controller does not send it again on reopen.

use crate::running::{Kind, Running};

/// No value: a controller's own end at 127.
const NONE: u8 = u8::MAX;
/// The controllers a reset (121) leaves alone: bank, volume and pan.
const UNRESET: [u8; 6] = [0, 7, 10, 32, 39, 42];

/// The value each controller holds because a control set it. Anything else
/// that moves the controller takes it out: that is playing, not a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sent {
    values: [u8; 128],
    changes: u32,
}

impl Default for Sent {
    fn default() -> Self {
        Self {
            values: [NONE; 128],
            changes: 0,
        }
    }
}

impl Sent {
    /// Whether `cc` may be kept: no pedal, which would come back held, and no
    /// channel mode message.
    #[must_use]
    pub fn keeps(cc: u8) -> bool {
        cc < 120 && !matches!(cc, 64 | 66 | 67 | 69)
    }

    /// Whether `running` is a control's callback.
    #[must_use]
    pub fn by_control(running: &Running) -> bool {
        matches!(running.kind(), Some(Kind::UiControl | Kind::UiControls))
    }

    /// The callback `running` set `cc` to `value` on every channel.
    pub fn record(&mut self, running: &Running, cc: u8, value: u8) {
        if Self::by_control(running) {
            self.keep(cc, value);
        } else if self.values.get(usize::from(cc)) != Some(&value) {
            self.put(cc, NONE);
        }
    }

    /// Keeps `value` for `cc`, as a control's.
    pub fn keep(&mut self, cc: u8, value: u8) {
        if Self::keeps(cc) {
            self.put(cc, value.min(127));
        }
    }

    /// `cc` arrived from outside.
    pub fn played(&mut self, cc: u8) {
        if cc == 121 {
            (0..120)
                .filter(|cc| !UNRESET.contains(cc))
                .for_each(|cc| self.put(cc, NONE));
        } else {
            self.put(cc, NONE);
        }
    }

    /// Forgets them all.
    pub fn clear(&mut self) {
        (0..128).for_each(|cc| self.put(cc, NONE));
    }

    /// Each controller kept, with its value.
    pub fn iter(&self) -> impl Iterator<Item = (u8, u8)> + '_ {
        (0u8..)
            .zip(self.values.iter().copied())
            .filter(|&(_, value)| value != NONE)
    }

    /// Counts every change.
    #[must_use]
    pub fn changes(&self) -> u32 {
        self.changes
    }

    fn put(&mut self, cc: u8, value: u8) {
        if let Some(v) = self.values.get_mut(usize::from(cc))
            && *v != value
        {
            *v = value;
            self.changes = self.changes.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NoteRef;
    use crate::running::CallbackContext;

    fn set(sent: &mut Sent, context: CallbackContext, cc: u8, value: u8) {
        sent.record(&Running::new(context), cc, value);
    }

    fn kept(sent: &Sent) -> Vec<(u8, u8)> {
        sent.iter().collect()
    }

    const DIAL: CallbackContext = CallbackContext::UiControl { id: 1 };

    #[test]
    fn only_what_a_control_set_last_is_kept() {
        let note = NoteRef::from_event_id(0x0003_0002).unwrap();
        for (context, keeps) in [
            (DIAL, true),
            (CallbackContext::UiControls { id: 1 }, true),
            (CallbackContext::UiUpdate { id: 1 }, false),
            (CallbackContext::AsyncComplete, false),
            (CallbackContext::PersistenceChanged, false),
            (CallbackContext::Note { event: note }, false),
            (CallbackContext::Controller { cc: 1 }, false),
            (CallbackContext::Listener { signal: 1 }, false),
        ] {
            let mut sent = Sent::default();
            set(&mut sent, context, 100, 30);
            assert_eq!(!kept(&sent).is_empty(), keeps, "{context:?}");
            // Moving a dial's controller elsewhere takes it out; setting the
            // value it has does not.
            set(&mut sent, DIAL, 100, 30);
            set(&mut sent, context, 100, 30);
            assert_eq!(kept(&sent), [(100, 30)], "{context:?}");
            set(&mut sent, context, 100, 31);
            assert_eq!(!kept(&sent).is_empty(), keeps, "{context:?}");
        }
    }

    #[test]
    fn a_played_controller_and_a_reset_take_it_out() {
        let mut sent = Sent::default();
        for cc in [1, 7, 84, 100] {
            set(&mut sent, DIAL, cc, 30);
        }
        sent.played(1);
        assert_eq!(kept(&sent), [(7, 30), (84, 30), (100, 30)]);
        let before = sent.changes();
        sent.played(121);
        assert_eq!(kept(&sent), [(7, 30)]);
        assert_ne!(sent.changes(), before);
        sent.clear();
        assert!(kept(&sent).is_empty());
    }

    #[test]
    fn pedals_modes_bend_and_pressure_are_never_kept() {
        let mut sent = Sent::default();
        for cc in [64, 66, 67, 69, 120, 121, 123, 127, 128, 129, 255] {
            set(&mut sent, DIAL, cc, 127);
        }
        assert!(kept(&sent).is_empty());
    }
}
