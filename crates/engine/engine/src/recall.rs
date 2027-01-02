//! Recalling saved values into the running scripts (a preset of the loaded
//! instrument) without building the engine again; see [`Recall`].

use kontra_plan::{Recall, Saved};
use kontra_vm::Text;

use crate::Engine;
use crate::queue::{EventQueue, Work};
use crate::script::{CallbackContext, Running};

impl Engine {
    /// What a recall does to this instrument's scripts, as `init` asked.
    #[must_use]
    pub fn recall_law(&self) -> Recall {
        self.recall
    }

    /// Recalls `saved` (by slot) into the scripts, keeping their state: every
    /// voice fades out, every slot's values land, then each slot's
    /// persistence-changed callback runs, `read_persistent_var` reading the
    /// recalled values. Returns the values recalled before.
    ///
    /// It runs as a load runs its first persistence-changed callback, off
    /// the audio thread (KSP manual: loading a snapshot stops the audio
    /// engine): zone edits and effect loads land at once, so the callback
    /// never waits on one, and the racks are built again after it. Not
    /// real-time.
    pub fn recall(&mut self, saved: Box<[Saved]>) -> Box<[Saved]> {
        self.reset();
        self.recall_epoch = self.recall_epoch.wrapping_add(1);
        self.requests.clear();
        self.staged_fx.clear();
        self.bus_outputs.fill(None);
        for (slot, values) in (0u8..).zip(saved.iter()) {
            self.write_saved(slot, &values.ints, &values.texts);
        }
        let old = std::mem::replace(&mut self.recalled, saved);
        let plan_before = std::sync::Arc::clone(&self.plan);
        self.building = true;
        (0u8..)
            .take(self.recalled.len())
            .for_each(|slot| self.persistence_changed(slot));
        self.run_load_waits();
        self.zones_moved();
        if !std::sync::Arc::ptr_eq(&plan_before, &self.plan) && self.plan.graph.is_none() {
            let p = &self.plan;
            self.graph = kontra_racks::graph::GraphRuntime::lowered(
                p,
                self.rate,
                crate::MAX_SPAN as usize,
                &p.impulses,
            );
        }
        self.building = false;
        // What `read_persistent_var` reloaded matters to a load's init only.
        self.reloaded.clear();
        self.rebuild_racks();
        self.build_chains();
        old
    }

    /// Resets the engine as a snapshot load does (KSP manual: "Loading a
    /// snapshot always resets Kontakt's audio engine"): every voice fades
    /// out, every note counts as released (its pending end starts nothing)
    /// and every callback waiting to go on ends. Allocates nothing.
    pub fn reset(&mut self) {
        self.steal_where(self.fade_frames(), |_| true);
        self.notes.release_all();
        self.pedal.fill(false);
        self.pedal_raw.fill(false);
        self.sostenuto.fill(false);
        self.lines.fill(crate::mono::Line::default());
        let mut queue = std::mem::replace(&mut self.queue, EventQueue::new(0));
        queue.retain(|work| match *work {
            Work::Resume(slot, co, ..) => {
                if let Some(vm) = self.vm_mut(slot) {
                    vm.cancel(co);
                }
                self.clear_frame(slot, co);
                false
            }
            _ => true,
        });
        self.queue = queue;
        for vm in self.vms.iter_mut().flatten() {
            vm.reset_state();
        }
        // They were the old values' settings.
        self.written.clear();
    }

    /// The engine parameters the scripts' controls set, in no order; none
    /// before [`Self::keep_written_pars`].
    #[must_use]
    pub fn written_pars(&self) -> &[crate::WrittenPar] {
        self.written.list()
    }

    /// Counts every change to [`Self::written_pars`].
    #[must_use]
    pub fn written_changes(&self) -> u32 {
        self.written.changes()
    }

    /// Runs `edit`, by which the host changes the sound and which it saves
    /// itself: [`Self::written_pars`] keeps none of what it moved.
    pub fn edited_by_host(&mut self, edit: impl FnOnce(&mut Self)) {
        self.read_written(crate::written::Written::before_edit);
        edit(self);
        self.read_written(crate::written::Written::after_edit);
    }

    fn read_written(&mut self, f: fn(&mut crate::written::Written, crate::written::Read<'_>)) {
        if self.written.list().is_empty() {
            return;
        }
        let mut written = std::mem::take(&mut self.written);
        let running = std::mem::replace(&mut self.running, Running::IDLE);
        f(&mut written, &mut |p| {
            self.running.slot = p.script;
            let [group, slot, generic] = p.at;
            // An emptied slot would read as 0.
            let there = !self.absent(p.par, group, slot, generic);
            there.then(|| self.get_engine_par(p.par, group, slot, generic))?
        });
        (self.written, self.running) = (written, running);
    }

    /// Keeps the engine parameters the scripts' controls set from here on, for
    /// a project to save. It begins with the `saved` ones, set again in the
    /// order given now that the scripts have initialised. Not real-time.
    pub fn keep_written_pars(&mut self, saved: impl IntoIterator<Item = crate::WrittenPar>) {
        self.written.start();
        let running = std::mem::replace(&mut self.running, Running::IDLE);
        for p in saved {
            self.running.slot = p.script;
            let [group, slot, generic] = p.at;
            if self.set_engine_par(p.par, p.value, group, slot, generic) {
                self.written.keep(p);
            }
        }
        self.running = running;
        if !self.written.list().is_empty() {
            self.rebuild_racks();
            self.build_chains();
            self.follow_knobs(true);
        }
    }

    /// `read_persistent_var`: the saved values of the running slot in
    /// `range` (texts or numbers) back into its cells, as recalled last or
    /// as loaded.
    pub(crate) fn read_persistent(
        &mut self,
        range: std::ops::Range<u32>,
        text: bool,
        cells: &mut [i64],
        text_cells: &mut [Text],
    ) {
        let slot = self.running.slot;
        if self.building {
            self.reloaded.push((slot, range.clone(), text));
        }
        let recalled = std::mem::take(&mut self.recalled);
        let plan = std::sync::Arc::clone(&self.plan);
        let (ints, texts) = match (
            recalled.get(usize::from(slot)),
            plan.scripts.get(usize::from(slot)),
        ) {
            (Some(s), _) => (s.ints.as_slice(), s.texts.as_slice()),
            (None, Some(s)) => (s.restore.as_slice(), s.restore_texts.as_slice()),
            (None, None) => (&[][..], &[][..]),
        };
        if text {
            for &(cell, value) in in_range(texts, &range) {
                if let Some(t) = text_cells.get_mut(cell as usize) {
                    *t = value;
                }
            }
        } else {
            for &(cell, value) in in_range(ints, &range) {
                let value = self.saved_value(slot, cell, value, true);
                if let Some(c) = cells.get_mut(cell as usize) {
                    *c = value;
                }
            }
        }
        self.recalled = recalled;
    }

    /// The end of `on init` at load: slot `slot`'s saved values land, except
    /// in the cells `read_persistent_var` already reloaded. The script's
    /// later writes to those stand (Kontakt 8.13.1: ANALOG reloads
    /// `%steps__n`, zeroes two of its cells and saves them as 0).
    pub(crate) fn restore_after_init(&mut self, slot: u8) {
        let plan = std::sync::Arc::clone(&self.plan);
        let Some(script) = plan.scripts.get(usize::from(slot)) else {
            return;
        };
        let reloaded = std::mem::take(&mut self.reloaded);
        let fresh = |cell: u32, text: bool| {
            let mut here = reloaded.iter().filter(|r| r.0 == slot && r.2 == text);
            !here.any(|r| r.1.contains(&cell))
        };
        for &(cell, value) in script.restore.iter().filter(|e| fresh(e.0, false)) {
            self.write_saved(slot, &[(cell, value)], &[]);
        }
        for &(cell, text) in script.restore_texts.iter().filter(|e| fresh(e.0, true)) {
            self.write_saved(slot, &[], &[(cell, text)]);
        }
        self.reloaded = reloaded;
    }

    /// Writes saved values into slot `slot`'s cells (a menu's saved entry
    /// back to its value).
    pub(crate) fn write_saved(&mut self, slot: u8, ints: &[(u32, i64)], texts: &[(u32, Text)]) {
        for &(cell, value) in ints {
            let value = self.saved_value(slot, cell, value, false);
            if let Some(vm) = self.vm_mut(slot) {
                vm.set_cell(cell as usize, value);
            }
        }
        if let Some(vm) = self.vm_mut(slot) {
            texts
                .iter()
                .for_each(|&(cell, t)| vm.set_text(cell as usize, t));
        }
    }

    pub(crate) fn persistence_changed(&mut self, slot: u8) {
        let script = self.plan.scripts.get(usize::from(slot));
        if let Some(changed) = script.and_then(|s| s.callbacks.persistence_changed) {
            self.run_callback(
                slot,
                changed,
                Running::new(CallbackContext::PersistenceChanged),
            );
        }
    }

    /// Runs, while the load still holds the engine, the script work that
    /// load-time callbacks left due within [`LOAD_WINDOW_SECONDS`]: their
    /// waits, the `on async_complete` of what they loaded (a load reads its
    /// files at once) and what those wait on. In the original this script time
    /// passes within milliseconds of the load; here, once loading ends, a
    /// resumed chain runs a few loop turns a block (`BLOCK_SCRIPT_TURNS`),
    /// so a MIDI player reloading twelve patterns would stay deaf for
    /// seconds. Every wait keeps its due time, so work after the window, a
    /// script's endless timed loop included, goes on as it would have.
    pub(crate) fn run_load_waits(&mut self) {
        let window = (f64::from(self.rate) * LOAD_WINDOW_SECONDS) as u64;
        let until = kontra_time::SampleTime(self.now.0.saturating_add(window));
        let mut other = Vec::new();
        while let Some((due, work)) = self.queue.pop_due(until) {
            match work {
                Work::Resume(..) | Work::Async { .. } => self.dispatch(due, work),
                _ => other.push((due, work)),
            }
        }
        for (due, work) in other {
            if !self.queue.push_due(due, work) {
                self.stats.events_refused += 1;
            }
        }
    }
}

/// Script time a load runs ahead of the audio ([`Engine::run_load_waits`]).
// ponytail: a fixed window; a load chain needing more goes on in blocks.
const LOAD_WINDOW_SECONDS: f64 = 0.25;

/// The writes to cells in `range`, of `saved` sorted by cell.
fn in_range<'a, T>(saved: &'a [(u32, T)], range: &std::ops::Range<u32>) -> &'a [(u32, T)] {
    let from = saved.partition_point(|(cell, _)| *cell < range.start);
    let to = saved.partition_point(|(cell, _)| *cell < range.end);
    saved.get(from..to).unwrap_or_default()
}
