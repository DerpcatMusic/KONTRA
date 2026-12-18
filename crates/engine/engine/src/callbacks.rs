//! Running script callbacks, slot after slot. A note passes each slot's note
//! callback in turn, moving on when the callback returns or first waits; a
//! note a callback plays passes only the slots after it, and the notes
//! through every slot start when the callback that let them through returns.

use std::sync::Arc;

use kontra_time::SampleTime;
use kontra_vm::{HostValue, Step, Vm};
use kontra_voice::FadeTarget;

use crate::ledger::{NoteRef, Releases};
use crate::queue::{Due, Exit, Work};
use crate::script::{
    CallbackContext, CallbackFrame, EngineHost, Kind, MultiBridge, Running, ScriptPlan,
};
use crate::{BLOCK_SCRIPT_TURNS, Engine, ReleaseZones, Trigger};

impl Engine {
    #[inline]
    fn co_mask_slot(&self, slot: u8, co: kontra_vm::CoId) -> usize {
        self.co_mask_base
            .get(usize::from(slot))
            .map_or(self.cb_mask_slot, |&base| base + usize::from(co.index()))
    }

    /// Stores the typed callback frame for coroutine `co` in script `slot`.
    pub(crate) fn store_frame(&mut self, slot: u8, co: kontra_vm::CoId, frame: CallbackFrame) {
        if let Some(cell) = self
            .co_frames
            .get_mut(usize::from(slot))
            .and_then(|frames| frames.get_mut(usize::from(co.index())))
        {
            *cell = Some(frame);
        }
    }

    fn save_running_frame(&mut self, slot: u8, co: kontra_vm::CoId) {
        if let Some(context) = self.running.context {
            self.store_frame(
                slot,
                co,
                CallbackFrame {
                    generation: co.generation(),
                    context,
                    callback_id: self.running.callback_id,
                },
            );
        }
    }

    fn load_frame(&self, slot: u8, co: kontra_vm::CoId) -> Option<CallbackFrame> {
        self.co_frames
            .get(usize::from(slot))
            .and_then(|frames| frames.get(usize::from(co.index())))
            .copied()
            .flatten()
            .filter(|f| f.generation == co.generation())
    }

    /// Clears the typed callback frame once `co` finishes or is cancelled.
    pub(crate) fn clear_frame(&mut self, slot: u8, co: kontra_vm::CoId) {
        self.tick_waits
            .retain(|tw| !(tw.slot == slot && tw.co == co));
        if let Some(cell) = self
            .co_frames
            .get_mut(usize::from(slot))
            .and_then(|frames| frames.get_mut(usize::from(co.index())))
            && cell.is_some_and(|f| f.generation == co.generation())
        {
            *cell = None;
        }
        if let Some(streak) = self
            .co_wait_streak
            .get_mut(usize::from(slot))
            .and_then(|streaks| streaks.get_mut(usize::from(co.index())))
        {
            *streak = 0;
        }
    }

    #[cfg(feature = "trace")]
    fn trace_callback(&mut self, slot: u8, running: Running, resume: bool) {
        if let Some(trace) = &mut self.trace {
            trace.push(crate::TraceEvent::Callback {
                frame: self.now.0,
                slot,
                kind: running.callback_type(),
                id: running.callback_id,
                note_id: running.event().map(crate::NoteRef::event_id),
                controller: running.controller(),
                control: running.ui(),
                resume,
            });
        }
    }

    fn schedule_resume(&mut self, slot: u8, vm: &mut Vm, co: kontra_vm::CoId, due: Due) {
        let wait = vm.wait_epoch(co).unwrap_or(0);
        if !self.queue.push_due(due, Work::Resume(slot, co, wait)) {
            self.stats.events_refused += 1;
            vm.cancel(co);
            self.clear_frame(slot, co);
        }
    }

    fn finish_turn(&mut self, mark: usize) {
        self.forward_from(mark);
        self.start_pending();
        while let Some((slot, id, value)) = self.linked.pop_front() {
            self.set_control(slot, id, value);
        }
    }

    /// The plan of the slot whose callback runs.
    pub(crate) fn script(&self) -> Option<&ScriptPlan> {
        self.plan.scripts.get(usize::from(self.running.slot))
    }

    /// Runs slot `slot`'s callback at `entry` now.
    pub(crate) fn run_callback(&mut self, slot: u8, entry: u32, running: Running) -> Running {
        self.run_with_opts_bridge(slot, running, false, None, |vm, context| {
            vm.start(entry, context)
        })
    }

    /// Runs slot `slot`'s callback at `entry` now with an optional rack [`MultiBridge`].
    pub(crate) fn run_callback_with_bridge<'b>(
        &mut self,
        slot: u8,
        entry: u32,
        running: Running,
        bridge: Option<&mut (dyn MultiBridge + 'b)>,
    ) -> Running {
        self.run_with_opts_bridge(slot, running, false, bridge, |vm, context| {
            vm.start(entry, context)
        })
    }

    /// Runs slot `slot`'s callback at `entry`, deferring voice refresh flushing
    /// to the caller's batch boundary.
    fn run_callback_deferred(&mut self, slot: u8, entry: u32, running: Running) -> Running {
        self.run_with_opts_bridge(slot, running, true, None, |vm, context| {
            vm.start(entry, context)
        })
    }

    fn run_with(
        &mut self,
        slot: u8,
        running: Running,
        start: impl FnOnce(&mut Vm, u64) -> Option<kontra_vm::CoId>,
    ) -> Running {
        self.run_with_opts_bridge(slot, running, false, None, start)
    }

    fn run_with_opts(
        &mut self,
        slot: u8,
        running: Running,
        defer_flush: bool,
        start: impl FnOnce(&mut Vm, u64) -> Option<kontra_vm::CoId>,
    ) -> Running {
        self.run_with_opts_bridge(slot, running, defer_flush, None, start)
    }

    fn run_with_opts_bridge<'b>(
        &mut self,
        slot: u8,
        mut running: Running,
        defer_flush: bool,
        bridge: Option<&mut (dyn MultiBridge + 'b)>,
        start: impl FnOnce(&mut Vm, u64) -> Option<kontra_vm::CoId>,
    ) -> Running {
        if self
            .script_bypassed
            .get(usize::from(slot))
            .copied()
            .unwrap_or(false)
        {
            return running;
        }
        self.ids.callbacks = (self.ids.callbacks + 1) & 0xF_FFFF;
        running.callback_id = self.ids.callbacks;
        running.slot = slot;
        let outer = std::mem::replace(&mut self.running, running);
        let mark = self.forward.len();
        if let Some(mut vm) = self.take_vm(slot) {
            if let Some(co) = start(&mut vm, running.vm_context()) {
                self.stats.script_starts += 1;
                if self.running.event().is_none() {
                    let s = self.co_mask_slot(slot, co);
                    self.running.mask_slot = s;
                    self.masks.reset(s);
                }
                if let Some(streak) = self
                    .co_wait_streak
                    .get_mut(usize::from(slot))
                    .and_then(|streaks| streaks.get_mut(usize::from(co.index())))
                {
                    *streak = 0;
                }
                self.save_running_frame(slot, co);
                #[cfg(feature = "trace")]
                self.trace_callback(slot, running, false);
                self.step_script_with_bridge(slot, &mut vm, co, Due::at(self.now), bridge);
            }
            self.put_vm(slot, vm);
        }
        let ran = std::mem::replace(&mut self.running, outer);
        self.finish_turn(mark);
        if !defer_flush && outer.context.is_none() {
            self.flush_all_refreshes();
            if !self.in_dispatch {
                self.flush_deferred_refreshes();
            }
        }
        ran
    }

    /// Fires `on ui_update` on every script slot that defines it (used when host
    /// automation or external parameter changes mutate engine state).
    pub(crate) fn fire_ui_update(&mut self) {
        if self.building || self.running.context.is_some() {
            return;
        }
        let plan = Arc::clone(&self.plan);
        for (slot, script) in (0u8..).zip(&plan.scripts) {
            if let Some(entry) = script.callbacks.ui_update {
                self.run_callback_deferred(
                    slot,
                    entry,
                    Running::new(CallbackContext::UiUpdate { id: -1 }),
                );
            }
        }
        self.flush_all_refreshes();
        if !self.in_dispatch {
            self.flush_deferred_refreshes();
        }
    }

    fn run_widget(&mut self, slot: u8, n: u32, stage: impl FnOnce(&mut kontra_vm::Vm)) -> bool {
        let entry = self
            .plan
            .scripts
            .get(usize::from(slot))
            .and_then(|s| s.callbacks.widget);
        if let (Some(entry), Some(vm)) = (entry, self.vm_mut(slot)) {
            stage(vm);
            let id = i32::try_from(n).unwrap_or(i32::MAX);
            self.run_callback(slot, entry, Running::new(CallbackContext::UiControl { id }));
            return true;
        }
        false
    }

    pub fn set_widget(&mut self, slot: u8, n: u32, value: f64, cell: Option<u32>) {
        self.set_widget_mouse(slot, n, value, cell, 0);
    }
    pub fn set_widget_mouse(&mut self, slot: u8, n: u32, value: f64, cell: Option<u32>, mouse: u8) {
        let prev = std::mem::replace(&mut self.mouse_event_type, mouse);
        self.run_widget(slot, n, |vm| vm.stage_widget(n, value, cell));
        self.mouse_event_type = prev;
    }
    pub fn set_widget_text(&mut self, slot: u8, n: u32, text: &str) -> bool {
        self.run_widget(slot, n, |vm| vm.stage_widget_text(n, text))
    }

    /// Reads each route onto a script knob at control rate, moving changed knobs.
    /// Zero heap allocations and zero `Arc::clone(&self.plan)` on the audio thread.
    pub(crate) fn follow_knobs(&mut self, loading: bool) {
        if self.plan.knob_mods.is_empty() {
            return;
        }
        let live = crate::racks::Live {
            behaviour: &self.behaviour,
            scripts: &self.script_mods,
            now: self.now,
            seconds: (self.now.0 as f64 / f64::from(self.rate)) as f32,
            tempo: self.tempo,
        };
        self.knobs.follow(&live);
        for (dst, k) in self.knob_read_scratch.iter_mut().zip(&self.plan.knob_mods) {
            *dst = self.knobs.read(&live, k.source).unwrap_or(0.0);
        }
        let mut moved = std::mem::take(&mut self.knob_moved_scratch);
        moved.clear();
        for (n, k) in self.plan.knob_mods.iter().enumerate() {
            let same = |o: &crate::KnobModPlan| (o.slot, o.id) == (k.slot, k.id);
            if self.plan.knob_mods.iter().position(same) != Some(n) {
                continue;
            }
            let (mut scale, mut add) = (0.0f32, 0.0f32);
            for (o, &m) in self
                .plan
                .knob_mods
                .iter()
                .zip(self.knob_read_scratch.iter())
                .skip(n)
            {
                if same(o) {
                    if o.scale {
                        scale += m;
                    } else {
                        add += m;
                    }
                }
            }
            let has_route_base = loading
                && self
                    .vms
                    .get_mut(usize::from(k.slot))
                    .and_then(Option::as_mut)
                    .is_none_or(|vm| vm.control_has_route_base(k.id));
            if let Some([initial, last]) = self.knob_reads.get_mut(n) {
                let reading = [scale, add];
                if has_route_base {
                    *initial = reading;
                    *last = reading;
                } else if reading != *last {
                    *last = reading;
                    if moved.len() < moved.capacity() {
                        moved.push((
                            k.slot,
                            k.id,
                            f64::from(scale) - f64::from(initial[0]),
                            f64::from(add) - f64::from(initial[1]),
                        ));
                    }
                }
            }
        }
        for &(slot, id, scale, add) in &moved {
            let running = Running::new(CallbackContext::UiControl { id });
            self.run_with_opts(slot, running, true, |vm, context| {
                vm.control_mod(id, scale, add, context)
            });
        }
        if !moved.is_empty() && self.running.context.is_none() {
            self.flush_all_refreshes();
        }
        moved.clear();
        self.knob_moved_scratch = moved;
    }

    /// The UI or the host moved control `id` of script `slot` to `value`.
    pub fn set_control(&mut self, slot: u8, id: i32, value: i64) {
        self.set_control_mouse(slot, id, value, 0);
    }
    /// Like [`Self::set_control`], with the `ui_xy` mouse event type its
    /// callback reads as `$NI_MOUSE_EVENT_TYPE` (1 down, 2 up, 3 drag).
    pub fn set_control_mouse(&mut self, slot: u8, id: i32, value: i64, mouse: u8) {
        let prev = std::mem::replace(&mut self.mouse_event_type, mouse);
        self.set_control_at(slot, id, value);
        self.mouse_event_type = prev;
    }
    fn set_control_at(&mut self, slot: u8, id: i32, value: i64) {
        let Some(script) = self.plan.scripts.get(usize::from(slot)) else {
            return;
        };
        if script.foreign.is_some() {
            let val = f64::from_bits(value as u64);
            if !val.is_finite() {
                return;
            }
            let running = Running::new(CallbackContext::UiControl { id });
            self.run_with(slot, running, |vm, context| vm.control(id, val, context));
            return;
        }
        let own = script
            .callbacks
            .ui_control
            .iter()
            .find(|(i, _)| *i == id)
            .and_then(|&(_, o)| o);
        let entries = [
            (
                CallbackContext::UiControls { id },
                script.callbacks.ui_controls,
            ),
            (CallbackContext::UiControl { id }, own),
            (CallbackContext::UiUpdate { id }, script.callbacks.ui_update),
        ];
        let n = self.control_index_in(slot, id);
        if n.is_none() && own.is_none() {
            return;
        }
        let (cell, len) = self
            .plan
            .scripts
            .get(usize::from(slot))
            .map_or((None, 0), |s| {
                (
                    n.and_then(|i| s.controls.cells.get(i).copied().flatten()),
                    n.and_then(|i| s.controls.steps.get(i))
                        .copied()
                        .unwrap_or(0),
                )
            });
        let vm = self.vms.get_mut(usize::from(slot)).and_then(Option::as_mut);
        if let (Some(cell), Some(vm), Some(at)) = (cell, vm, self.ui.take_cell(slot, n, len)) {
            vm.set_cell((cell + at) as usize, value);
        }
        self.ui
            .select(slot, n, i32::try_from(value).unwrap_or(i32::MIN));
        for (context, entry) in entries {
            if let Some(entry) = entry {
                self.run_callback_deferred(slot, entry, Running::new(context));
            }
        }
        if self.running.context.is_none() {
            self.flush_all_refreshes();
            if !self.in_dispatch {
                self.flush_deferred_refreshes();
            }
        }
    }

    pub(crate) fn start_async(&mut self, exit: Exit) -> i32 {
        let (slot, id) = (self.running.slot, self.next_async_id());
        self.queue_async(slot, id, exit);
        id
    }

    pub(crate) fn queue_async(&mut self, slot: u8, id: i32, exit: Exit) {
        if !self.queue.push(self.now, Work::Async { slot, id, exit }) {
            self.stats.events_refused += 1;
            self.finish_async(id);
        }
    }

    fn finish_async(&mut self, id: i32) {
        for r in self.ids.running.iter_mut().filter(|r| **r == id) {
            *r = 0;
        }
    }

    pub(crate) fn next_async_id(&mut self) -> i32 {
        let id = self.ids.async_last.wrapping_add(1).max(1);
        self.ids.async_last = id;
        if let Some(free) = self.ids.running.iter_mut().find(|r| **r == 0) {
            *free = id;
        }
        id
    }

    pub(crate) fn async_complete(&mut self, slot: u8, id: i32, exit: Exit) {
        self.ids.async_exit = exit;
        self.ids.async_done = id;
        self.finish_async(id);
        if let Some(entry) = self
            .plan
            .scripts
            .get(usize::from(slot))
            .and_then(|s| s.callbacks.async_complete)
        {
            self.run_callback(slot, entry, Running::new(CallbackContext::AsyncComplete));
        }
        // Dispatch completion to any other script slots subscribed via `subscribe_async`.
        let mut notify_mask: u32 = 0;
        for &(sub_id, sub_slot, mode) in &self.async_subs {
            if mode != 0
                && (sub_id == id || sub_id <= 0)
                && let Ok(target) = u8::try_from(sub_slot)
                && target != slot
                && usize::from(target) < 32
            {
                notify_mask |= 1u32 << target;
            }
        }
        for target in 0..self.plan.scripts.len().min(32) {
            if notify_mask & (1u32 << target) != 0
                && let Some(entry) = self
                    .plan
                    .scripts
                    .get(target)
                    .and_then(|s| s.callbacks.async_complete)
            {
                self.ids.async_exit = exit;
                self.ids.async_done = id;
                self.run_callback(
                    target as u8,
                    entry,
                    Running::new(CallbackContext::AsyncComplete),
                );
            }
        }
    }

    /// A waiting callback's time, `due`, has come.
    pub(crate) fn resume_with_bridge<'b>(
        &mut self,
        slot: u8,
        co: kontra_vm::CoId,
        wait: u32,
        due: Due,
        bridge: Option<&mut (dyn MultiBridge + 'b)>,
    ) {
        let mark = self.forward.len();
        if let Some(mut vm) = self.take_vm(slot) {
            if vm.wait_epoch(co) != Some(wait) {
                return self.put_vm(slot, vm);
            }
            let frame = self.load_frame(slot, co);
            if self.block_end > self.now && frame.is_some_and(|f| f.context.kind() == Kind::Init) {
                let left = BLOCK_SCRIPT_TURNS.saturating_sub(self.block_turns);
                if left == 0
                    && self
                        .queue
                        .push_due(Due::at(self.block_end), Work::Resume(slot, co, wait))
                {
                    self.stats.resumes_deferred += 1;
                    return self.put_vm(slot, vm);
                }
                self.fuel = u32::try_from(left).unwrap_or(0);
            }
            self.stats.script_resumes += 1;
            self.running = match frame {
                Some(frame) => {
                    let mut r = Running::from_frame(slot, frame);
                    if r.event().is_none() {
                        r.mask_slot = self.co_mask_slot(slot, co);
                    }
                    r
                }
                None => Running {
                    slot,
                    mask_slot: self.co_mask_slot(slot, co),
                    ..Running::IDLE
                },
            };
            #[cfg(feature = "trace")]
            self.trace_callback(slot, self.running, true);
            let turns = self.stats.script_turns;
            self.step_script_with_bridge(slot, &mut vm, co, due, bridge);
            self.block_turns += self.stats.script_turns - turns;
            self.put_vm(slot, vm);
        }
        self.running = Running::IDLE;
        self.finish_turn(mark);
        self.flush_all_refreshes();
        if !self.in_dispatch {
            self.flush_deferred_refreshes();
        }
    }

    pub(crate) fn stop_wait(&mut self, id: i32, rest: bool) -> HostValue {
        if self.stop_waits.len() < self.stop_waits.capacity() {
            self.stop_waits.push((self.running.slot, id as u32, rest));
        }
        HostValue::Nothing
    }

    pub(crate) fn reset_rls_trig_counter(&mut self, key: i32) -> HostValue {
        if let Some(r) = self.behaviour.rls_reset.get_mut(key as usize) {
            *r = self.now.0;
        }
        HostValue::Nothing
    }

    fn take_vm(&mut self, slot: u8) -> Option<Vm> {
        self.vms.get_mut(usize::from(slot))?.take()
    }

    fn put_vm(&mut self, slot: u8, mut vm: Vm) {
        while let Some(i) = self.stop_waits.iter().position(|s| s.0 == slot) {
            let (_, id, rest) = self.stop_waits.swap_remove(i);
            let matches = |context| Running::callback_id_of(context) == id & 0xF_FFFF;
            if let Some((co, wait)) = vm.stop_wait(matches, rest) {
                for tw in &mut self.tick_waits {
                    if tw.slot == slot && tw.co == co {
                        tw.stopped = true;
                    }
                }
                if !self.queue.push(self.now, Work::Resume(slot, co, wait)) {
                    self.stats.events_refused += 1;
                    vm.cancel(co);
                    self.clear_frame(slot, co);
                }
            }
        }
        if let Some(cell) = self.vms.get_mut(usize::from(slot)) {
            *cell = Some(vm);
        }
    }

    /// Runs `co` from time `now` until it ends or waits.
    fn step_script_with_bridge<'b>(
        &mut self,
        slot: u8,
        vm: &mut Vm,
        co: kontra_vm::CoId,
        now: Due,
        bridge: Option<&mut (dyn MultiBridge + 'b)>,
    ) {
        let plan = Arc::clone(&self.plan);
        let Some(script) = plan.scripts.get(usize::from(slot)) else {
            return;
        };
        vm.set_fuel(std::mem::take(&mut self.fuel));
        let prev_co = self.running_co.replace(co);
        let step = {
            let mut host = EngineHost {
                engine: self,
                bridge,
            };
            vm.run(&script.program, co, &mut host)
        };
        self.running_co = prev_co;
        self.stats.script_turns += u64::from(vm.last_turns());
        match step {
            Step::Wait(micros) => {
                self.save_running_frame(slot, co);
                self.wake(slot, vm, co, micros, now);
            }
            Step::Yield => {
                self.save_running_frame(slot, co);
                self.schedule_resume(slot, vm, co, Due::at(self.block_end));
            }
            Step::Done => {
                self.extras.clear_non_terminating(co.raw());
                self.clear_frame(slot, co);
            }
        }
        while let Some((spawned, waited)) = vm.spawned() {
            self.save_running_frame(slot, spawned);
            match waited {
                Some(micros) => self.wake(slot, vm, spawned, micros, now),
                None => self.schedule_resume(slot, vm, spawned, now),
            }
        }
    }

    fn wake(&mut self, slot: u8, vm: &mut Vm, co: kontra_vm::CoId, micros: u64, from: Due) {
        /// Consecutive sub-span `wait(micros)` threshold before a polling loop
        /// is coalesced onto the control-rate span grid (above 10,000 so finite
        /// 10 ms sub-frame chains keep exact microsecond timing).
        const SUB_SPAN_SPIN_LIMIT: u32 = 12_000;
        /// Consecutive zero-microsecond `wait(0)` threshold before coalescing
        /// an infinite zero-wait loop onto the control-rate span grid.
        const ZERO_WAIT_SPIN_LIMIT: u32 = 64;

        let span_us = crate::MAX_SPAN.saturating_mul(1_000_000) / u64::from(self.rate).max(1);
        let non_terminating = self.extras.is_non_terminating(co.raw());
        let coalesce = if non_terminating {
            false
        } else if let Some(streak) = self
            .co_wait_streak
            .get_mut(usize::from(slot))
            .and_then(|streaks| streaks.get_mut(usize::from(co.index())))
        {
            if micros < span_us {
                *streak = streak.saturating_add(1);
                (micros == 0 && *streak >= ZERO_WAIT_SPIN_LIMIT) || *streak >= SUB_SPAN_SPIN_LIMIT
            } else {
                *streak = 0;
                false
            }
        } else {
            false
        };
        if coalesce {
            let base = from.frame.0.max(self.now.0);
            let next_grid = SampleTime((base / crate::MAX_SPAN + 1) * crate::MAX_SPAN);
            self.schedule_resume(slot, vm, co, Due::at(next_grid));
            return;
        }
        let frame = u128::from(Due::FRAME);
        let at = u128::from(from.part) + u128::from(micros) * u128::from(self.rate);
        let frames = u64::try_from(at / frame).unwrap_or(u64::MAX);
        let due = Due {
            frame: SampleTime(from.frame.0.saturating_add(frames)),
            part: u32::try_from(at % frame).unwrap_or(0),
        };
        self.schedule_resume(slot, vm, co, due);
    }

    /// Re-schedules active `wait_ticks` coroutines whenever host tempo changes.
    pub(crate) fn reschedule_tick_waits(&mut self) {
        let bpm = f64::from(self.tempo).max(1.0);
        let rate = f64::from(self.rate);
        for i in 0..self.tick_waits.len() {
            let Some(tw) = self.tick_waits.get(i).copied() else {
                continue;
            };
            let rem_ticks = (tw.target_ticks - self.tick_pos).max(0.0);
            let rem_frames = (rem_ticks / 960.0 * (60.0 / bpm) * rate).round() as u64;
            let wait_epoch = self
                .vms
                .get_mut(usize::from(tw.slot))
                .and_then(|v| v.as_mut())
                .and_then(|vm| vm.bump_wait_epoch(tw.co));
            if let Some(wait) = wait_epoch {
                let due = Due::at(SampleTime(self.now.0.saturating_add(rem_frames)));
                let _ = self.queue.push_due(due, Work::Resume(tw.slot, tw.co, wait));
            }
        }
    }

    fn forward_from(&mut self, mark: usize) {
        let mut i = mark;
        while let Some(&note) = self.forward.get(i) {
            self.pass_note(note);
            i += 1;
        }
        self.forward.truncate(mark);
    }

    pub(crate) fn pass_note(&mut self, note: NoteRef) {
        let mut queued = false;
        while let Some(n) = self.notes.get_mut(note).filter(|n| !n.ignored) {
            let slot = n.pass;
            let channel = n.host.port_channel();
            let Some(entry) = self
                .plan
                .scripts
                .get(usize::from(slot))
                .map(|s| s.callbacks.note)
            else {
                break;
            };
            n.pass = slot.saturating_add(1);
            if usize::from(n.pass) == self.plan.scripts.len() {
                self.queue_start(note);
                queued = true;
            }
            if let Some(entry) = entry.filter(|_| self.script_allows_channel(slot, channel)) {
                self.run_callback_deferred(
                    slot,
                    entry,
                    Running::new(CallbackContext::Note { event: note }),
                );
            }
        }
        if !queued {
            self.queue_start(note);
        }
        if self.running.context.is_none() {
            self.flush_all_refreshes();
        }
    }

    pub(crate) fn queue_start(&mut self, note: NoteRef) {
        if self.pending.len() == self.pending.capacity() {
            let notes = &self.notes;
            self.pending
                .retain(|&r| notes.get(r).is_some_and(|n| !n.started));
        }
        if self.pending.len() < self.pending.capacity() {
            self.pending.push(note);
        } else {
            self.stats.notes_refused += 1;
        }
    }

    pub(crate) fn release_callbacks(&mut self, note: NoteRef) -> Option<u8> {
        let channel = self.notes.get(note).map_or(0, |n| n.host.port_channel());
        let first = self.notes.get(note).map_or(0, |n| {
            let player = n.first.checked_sub(1);
            let hears = !n.noted_off
                && player
                    .and_then(|p| self.plan.scripts.get(usize::from(p)))
                    .is_none_or(|s| s.hears_own_releases);
            usize::from(if hears { player.unwrap_or(0) } else { n.first })
        });
        let total = self.plan.scripts.len();
        for idx in first..total {
            let Ok(slot) = u8::try_from(idx) else {
                break;
            };
            if let Some(entry) = self
                .plan
                .scripts
                .get(idx)
                .and_then(|s| s.callbacks.release)
                .filter(|_| self.script_allows_channel(slot, channel))
                && self
                    .run_callback_deferred(
                        slot,
                        entry,
                        Running::new(CallbackContext::Release { event: note }),
                    )
                    .ignore_release
            {
                if self.running.context.is_none() {
                    self.flush_all_refreshes();
                }
                return Some(slot);
            }
        }
        if self.running.context.is_none() {
            self.flush_all_refreshes();
        }
        None
    }

    pub(crate) fn start_pending(&mut self) {
        let mut pending = std::mem::take(&mut self.pending);
        for &note in &pending {
            let Some(n) = self.notes.get_mut(note) else {
                continue;
            };
            if n.started {
                continue;
            }
            n.started = true;
            if n.ignored || n.released {
                n.heard_before = None;
                continue;
            }
            let held = if self.zone_index.uses_held() {
                self.notes
                    .count(|n| n.started && !n.ignored && !n.is_up() && !n.pedal_held)
                    - 1
            } else {
                0
            };
            let scripted = self.plan.release_zones == ReleaseZones::WithNote;
            self.start_zones(note, true, |trigger| match trigger {
                Trigger::Attack => true,
                Trigger::First => held == 0,
                Trigger::Legato => held > 0,
                Trigger::Release => scripted,
            });
            let Some(n) = self.notes.get_mut(note) else {
                continue;
            };
            n.released |= n.fade.is_some_and(|(target, ..)| target == FadeTarget::End);
            if !scripted && n.releases == Releases::AtStart {
                self.start_zones(note, false, |trigger| trigger == Trigger::Release);
            }
            if let Some(n) = self.notes.get_mut(note) {
                n.heard_before = None;
            }
            self.behaviour.advance();
        }
        pending.clear();
        self.pending = pending;
    }
}

/// Maximum simultaneously tracked in-flight async IDs (`wait_async`, zero-alloc).
pub(crate) const MAX_RUNNING_ASYNC: usize = 256;

/// Ids the script host hands out.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ids {
    pub(crate) callbacks: u32,
    pub(crate) async_last: i32,
    pub(crate) async_done: i32,
    pub(crate) async_exit: Exit,
    pub(crate) running: [i32; MAX_RUNNING_ASYNC],
}

impl Ids {
    pub(crate) const START: Self = Self {
        callbacks: 0,
        async_last: 0,
        async_done: 0,
        async_exit: Exit::Done,
        running: [0; MAX_RUNNING_ASYNC],
    };
}

/// A script slot's listener timer (`set_listener`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Timer {
    every: u32,
    generation: u16,
    part: u32,
    frac: f64,
    armed: bool,
}

/// A slot's `$NI_SIGNAL_TIMER_MS` and `$NI_SIGNAL_TIMER_BEAT` timers.
pub(crate) type Timers = [Option<Timer>; 2];

const TIMER_MS: u8 = 3;
const TIMER_BEAT: u8 = 4;

impl Engine {
    fn timer_slot_mut(&mut self, slot: u8, signal: u8) -> Option<&mut Option<Timer>> {
        let idx = usize::from(signal.checked_sub(TIMER_MS)?);
        self.timers.get_mut(usize::from(slot))?.get_mut(idx)
    }

    pub(crate) fn set_listener(&mut self, signal: i32, par: i32) {
        let slot = self.running.slot;
        let Ok(signal) = u8::try_from(signal) else {
            return;
        };
        let every = match signal {
            TIMER_MS => par.max(0).unsigned_abs().max(1000),
            TIMER_BEAT => par.clamp(0, 24).unsigned_abs(),
            _ => {
                self.listen_transport(slot, signal, par != 0);
                return;
            }
        };
        let Some(timer) = self.timer_slot_mut(slot, signal) else {
            return;
        };
        let generation = timer.map_or(0, |t| t.generation).wrapping_add(1);
        *timer = (par > 0).then_some(Timer {
            every,
            generation,
            part: 0,
            frac: 0.0,
            armed: false,
        });
        self.arm(slot, signal);
    }

    fn timer(&self, slot: u8, signal: u8) -> Option<Timer> {
        let idx = usize::from(signal.checked_sub(TIMER_MS)?);
        *self.timers.get(usize::from(slot))?.get(idx)?
    }

    fn arm(&mut self, slot: u8, signal: u8) {
        let Some(timer) = self.timer(slot, signal) else {
            return;
        };
        let (frames, next_part, next_frac) = if signal == TIMER_MS {
            let frame = u128::from(Due::FRAME);
            let at = u128::from(timer.part) + u128::from(timer.every) * u128::from(self.rate);
            let frames = u64::try_from(at / frame).unwrap_or(u64::MAX).max(1);
            let next_part = u32::try_from(at % frame).unwrap_or(0);
            (frames, next_part, 0.0)
        } else {
            // Exact f64 fractional BPM (no `as u64` truncation) + DAW transport beat-grid phase lock.
            let bpm = f64::from(self.tempo).max(1.0);
            let divs = f64::from(timer.every.max(1));
            let frames_per_sub = (60.0 / bpm / divs) * f64::from(self.rate);
            if let Some(ticks) = self.transport_running_ticks() {
                let sub_pos = (ticks / 960.0) * divs;
                let mut rem = 1.0 - sub_pos.rem_euclid(1.0);
                if rem < 1e-6 {
                    rem = 1.0;
                }
                let frames = (rem * frames_per_sub).round().max(1.0) as u64;
                (frames, 0, 0.0)
            } else {
                let exact = timer.frac + frames_per_sub;
                let frames = (exact.floor() as u64).max(1);
                let next_frac = (exact - frames as f64).clamp(0.0, 1.0);
                (frames, 0, next_frac)
            }
        };
        let work = Work::Listen {
            slot,
            signal,
            generation: timer.generation,
        };
        let armed = self.queue.push(SampleTime(self.now.0 + frames), work);
        if let Some(Some(timer)) = self.timer_slot_mut(slot, signal) {
            timer.armed = armed;
            timer.part = next_part;
            timer.frac = next_frac;
        }
    }

    /// Re-arms active `$NI_SIGNAL_TIMER_BEAT` listeners on tempo or transport grid change.
    pub(crate) fn rearm_beat_timers(&mut self) {
        for slot in 0..self.timers.len() {
            let Ok(slot) = u8::try_from(slot) else {
                return;
            };
            if let Some(Some(t)) = self.timer_slot_mut(slot, TIMER_BEAT) {
                t.generation = t.generation.wrapping_add(1);
                t.frac = 0.0;
                t.armed = false;
                self.arm(slot, TIMER_BEAT);
            }
        }
    }

    pub(crate) fn rearm_timers(&mut self) {
        for slot in 0..self.timers.len() {
            let Ok(slot) = u8::try_from(slot) else {
                return;
            };
            for signal in [TIMER_MS, TIMER_BEAT] {
                if self.timer(slot, signal).is_some_and(|t| !t.armed) {
                    self.arm(slot, signal);
                }
            }
        }
    }

    pub(crate) fn listen_with_bridge<'b>(
        &mut self,
        slot: u8,
        signal: u8,
        generation: u16,
        bridge: Option<&mut (dyn MultiBridge + 'b)>,
    ) {
        if self
            .timer(slot, signal)
            .is_none_or(|t| t.generation != generation)
        {
            return;
        }
        self.run_listener_with_bridge(slot, signal, bridge);
        if self
            .timer(slot, signal)
            .is_some_and(|t| t.generation == generation)
        {
            self.arm(slot, signal);
        }
    }

    pub(crate) fn run_listener(&mut self, slot: u8, signal: u8) {
        self.run_listener_with_bridge(slot, signal, None);
    }

    pub(crate) fn run_listener_with_bridge<'b>(
        &mut self,
        slot: u8,
        signal: u8,
        bridge: Option<&mut (dyn MultiBridge + 'b)>,
    ) {
        if let Some(entry) = self
            .plan
            .scripts
            .get(usize::from(slot))
            .and_then(|s| s.callbacks.listener)
        {
            self.run_callback_with_bridge(
                slot,
                entry,
                Running::new(CallbackContext::Listener { signal }),
                bridge,
            );
        }
    }
}
