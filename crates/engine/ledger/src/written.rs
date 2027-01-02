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

/// What a parameter stands at now; `None` where it is gone.
pub type Read<'a> = &'a mut dyn FnMut(&WrittenPar) -> Option<i32>;

/// Every [`WrittenPar`], found by its place. It has no room and keeps nothing
/// until [`Self::start`]; recording never allocates.
#[derive(Default)]
pub struct Written {
    list: Vec<WrittenPar>,
    index: Box<[u16]>,
    order: u32,
    /// Whether more than one script has set some.
    shared: bool,
    /// Each one's order and what it read as, from [`Self::before_edit`].
    seen: Vec<(u32, Option<i32>)>,
}

impl Written {
    /// Makes the room and keeps from here on. Not real-time.
    pub fn start(&mut self) {
        self.list = Vec::with_capacity(KEPT);
        self.index = vec![EMPTY; PLACES].into();
        self.seen = Vec::with_capacity(KEPT);
    }

    /// The parameters kept, in no order.
    #[must_use]
    pub fn list(&self) -> &[WrittenPar] {
        &self.list
    }

    /// Counts every change kept so far.
    #[must_use]
    pub fn changes(&self) -> u32 {
        self.order
    }

    /// Notes what each reads as (`read`) before the host edits the sound.
    pub fn before_edit(&mut self, read: Read<'_>) {
        self.seen.clear();
        let seen = self.list.iter().map(|p| (p.order, read(p)));
        self.seen.extend(seen);
    }

    /// Forgets those the edit moved: the host saves its own edit, and a
    /// script's older value must not be set over it on reopen.
    pub fn after_edit(&mut self, read: Read<'_>) {
        let (kept, mut seen) = (self.list.len(), self.seen.iter());
        self.list.retain(|p| {
            seen.next()
                .is_none_or(|&(order, was)| order != p.order || was == read(p))
        });
        if self.list.len() == kept {
            return;
        }
        self.order = self.order.wrapping_add(1);
        self.index.fill(EMPTY);
        for (n, p) in (0u16..).zip(&self.list) {
            let mut place = p.place();
            while self.index.get(place).is_some_and(|&e| e != EMPTY) {
                place = (place + 1) % PLACES;
            }
            if let Some(entry) = self.index.get_mut(place) {
                *entry = n;
            }
        }
    }

    /// Whether another script has since set something else where `par` is set.
    fn overtaken(&self, par: &WrittenPar) -> bool {
        self.list.iter().any(|o| {
            o.script != par.script
                && o.order > par.order
                && o.value != par.value
                && o.at[..2] == par.at[..2]
        })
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

    /// Keeps `par`, as the latest when its value is new or another script's
    /// came between.
    pub fn keep(&mut self, mut par: WrittenPar) {
        let mut place = par.place();
        // Without room the index has no places.
        while let Some(&entry) = self.index.get(place) {
            match self.list.get(usize::from(entry)) {
                Some(old) if old.same_place(&par) => {
                    par.order = old.order;
                    if old.value != par.value || self.shared && self.overtaken(&par) {
                        self.order = self.order.wrapping_add(1);
                        par.order = self.order;
                        if let Some(old) = self.list.get_mut(usize::from(entry)) {
                            *old = par;
                        }
                    }
                    return;
                }
                Some(_) => place = (place + 1) % PLACES,
                None => {
                    if self.list.len() < KEPT {
                        self.order = self.order.wrapping_add(1);
                        par.order = self.order;
                        if let Some(entry) = self.index.get_mut(place) {
                            *entry = self.list.len() as u16;
                        }
                        self.shared |= self.list.first().is_some_and(|p| p.script != par.script);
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
    fn a_value_set_again_over_another_scripts_becomes_the_latest() {
        let other = WrittenPar {
            script: 1,
            ..par(7, 1)
        };
        let mut w = started();
        w.keep(par(1, 0));
        w.keep(other);
        w.keep(par(1, 0));
        let last = w.list().iter().max_by_key(|p| p.order).unwrap();
        assert_eq!((last.script, last.value), (0, 0));
        let changes = w.changes();
        w.keep(par(1, 0));
        assert_eq!(w.changes(), changes, "setting it again is no change");
    }

    #[test]
    fn only_what_an_edit_moved_is_forgotten_and_the_rest_is_still_found() {
        let mut w = started();
        for n in 0..KEPT as i32 {
            w.keep(par(n, n));
        }
        let (room, changes) = (w.list.capacity(), w.changes());
        w.before_edit(&mut |p| Some(p.value));
        // A script's answer to the edit is newer than the edit.
        w.keep(par(4, 40));
        w.after_edit(&mut |p| Some(p.value + i32::from(p.par % 2 == 0)));
        assert_ne!(w.changes(), changes);
        assert_eq!(w.list.len(), KEPT / 2 + 1);
        assert!(w.list.iter().all(|p| p.par == 4 || p.par % 2 == 1));
        for n in (1..KEPT as i32).step_by(2) {
            w.keep(par(n, n + 1));
        }
        assert_eq!(w.list.len(), KEPT / 2 + 1, "each was found again");
        assert_eq!(w.list.capacity(), room);
        let changes = w.changes();
        w.before_edit(&mut |p| Some(p.value));
        w.after_edit(&mut |p| Some(p.value));
        assert_eq!(w.changes(), changes);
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
