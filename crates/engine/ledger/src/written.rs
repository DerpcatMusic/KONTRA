//! The engine parameters a script's controls set, as a project saves them. A
//! script that switches an effect only from its button never does it again on
//! reopen.

use crate::running::{Kind, Running};

/// The most parameters kept; past it the first ones stay.
const KEPT: usize = 2048;
/// Places in the index, twice [`KEPT`] so a search ends soon.
const PLACES: usize = KEPT * 2;
const EMPTY: u16 = u16::MAX;

/// One parameter as a script last set it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WrittenPar {
    /// The script's slot.
    pub script: u8,
    /// The parameter's id in that script.
    pub par: i32,
    /// Group, slot and generic.
    pub at: [i32; 3],
    pub value: i32,
    /// Later changes have a higher one.
    pub order: u32,
}

impl WrittenPar {
    fn same_place(&self, other: &Self) -> bool {
        (self.script, self.par, self.at) == (other.script, other.par, other.at)
    }

    fn place(&self) -> usize {
        let mut h = u32::from(self.script) ^ self.par as u32;
        for n in self.at {
            h = (h ^ n as u32).wrapping_mul(0x9E37_79B1).rotate_left(13);
        }
        h as usize % PLACES
    }
}

/// Every [`WrittenPar`], found by its place. It has no room and keeps nothing
/// until [`Self::start`]; recording never allocates.
#[derive(Default)]
pub struct Written {
    list: Vec<WrittenPar>,
    index: Box<[u16]>,
    order: u32,
}

impl Written {
    /// Makes the room and keeps from here on. Not real-time.
    pub fn start(&mut self) {
        self.list = Vec::with_capacity(KEPT);
        self.index = vec![EMPTY; PLACES].into();
    }

    /// The parameters kept, in no order.
    #[must_use]
    pub fn list(&self) -> &[WrittenPar] {
        &self.list
    }

    /// Forgets them all, and goes on keeping.
    pub fn clear(&mut self) {
        self.list.clear();
        self.index.fill(EMPTY);
    }

    /// Keeps what the callback `running` set, when a control led to it: its
    /// own callback, also after a wait, or the end of the load it began. What
    /// a note, a controller or a listener sets is part of the playing, not of
    /// the project.
    pub fn record(&mut self, running: &Running, par: i32, value: i32, at: [i32; 3]) {
        if let Some(Kind::UiControl | Kind::UiControls | Kind::UiUpdate | Kind::AsyncComplete) =
            running.kind()
        {
            self.keep(WrittenPar {
                script: running.slot,
                par,
                at,
                value,
                order: 0,
            });
        }
    }

    /// Keeps `par`, as the latest when its value is new.
    pub fn keep(&mut self, mut par: WrittenPar) {
        let mut place = par.place();
        // Without room the index has no places.
        while let Some(entry) = self.index.get_mut(place) {
            match self.list.get_mut(usize::from(*entry)) {
                Some(old) if old.same_place(&par) => {
                    if old.value != par.value {
                        self.order = self.order.wrapping_add(1);
                        (old.value, old.order) = (par.value, self.order);
                    }
                    return;
                }
                Some(_) => place = (place + 1) % PLACES,
                None => {
                    if self.list.len() < KEPT {
                        self.order = self.order.wrapping_add(1);
                        par.order = self.order;
                        *entry = self.list.len() as u16;
                        self.list.push(par);
                    }
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NoteRef;
    use crate::running::CallbackContext;

    fn par(par: i32, value: i32) -> WrittenPar {
        WrittenPar {
            script: 0,
            par,
            at: [-1, 2, 0],
            value,
            order: 0,
        }
    }

    fn started() -> Written {
        let mut w = Written::default();
        w.start();
        w
    }

    #[test]
    fn a_parameter_set_again_keeps_its_last_value_and_its_later_order() {
        let mut w = started();
        w.keep(par(1, 10));
        w.keep(par(2, 20));
        w.keep(par(1, 11));
        let mut kept = w.list().to_vec();
        kept.sort_by_key(|p| p.order);
        let kept: Vec<_> = kept.iter().map(|p| (p.par, p.value)).collect();
        assert_eq!(kept, [(2, 20), (1, 11)]);
    }

    #[test]
    fn a_full_list_still_updates_what_it_holds_and_adds_none() {
        let mut w = started();
        let room = w.list.capacity();
        for n in 0..KEPT as i32 + 100 {
            w.keep(par(n, 1));
        }
        assert_eq!(w.list.len(), KEPT);
        w.keep(par(5, 9));
        assert!(w.list.iter().any(|p| (p.par, p.value) == (5, 9)));
        assert_eq!(w.list.capacity(), room, "recording must not allocate");
        w.clear();
        assert!(w.list().is_empty());
        w.keep(par(5, 9));
        assert_eq!((w.list().len(), w.list.capacity()), (1, room));
    }

    #[test]
    fn only_what_a_control_led_to_is_kept() {
        let note = NoteRef::from_event_id(0x0003_0002).unwrap();
        for (context, kept) in [
            (CallbackContext::UiControl { id: 1 }, true),
            (CallbackContext::UiControls { id: 1 }, true),
            (CallbackContext::UiUpdate { id: 1 }, true),
            (CallbackContext::AsyncComplete, true),
            (CallbackContext::Init, false),
            (CallbackContext::PersistenceChanged, false),
            (CallbackContext::Note { event: note }, false),
            (CallbackContext::Release { event: note }, false),
            (CallbackContext::Controller { cc: 1 }, false),
            (CallbackContext::Listener { signal: 1 }, false),
        ] {
            let mut w = started();
            w.record(&Running::new(context), 7, 1, [-1, 0, 1]);
            assert_eq!(!w.list().is_empty(), kept, "{context:?}");
        }
    }

    #[test]
    fn without_room_it_keeps_nothing_and_holds_no_memory() {
        let mut w = Written::default();
        w.keep(par(1, 10));
        assert_eq!((w.list().len(), w.list.capacity()), (0, 0));
    }
}
