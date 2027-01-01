//! Engine adapter for unified RT parameter edits, script bypass/hot-swap,
//! and zero-allocation [`EditFrame`] readback.

use std::sync::Arc;

use kontra_ir as ir;
pub use kontra_plan::edit::*;
use kontra_vm::{ExternalSync, Vm};

use crate::plan::Group;
use crate::{Engine, Plan, Work};

impl Engine {
    #[must_use]
    pub fn is_script_bypassed(&self, slot: u8) -> bool {
        self.script_bypassed
            .get(usize::from(slot))
            .copied()
            .unwrap_or(false)
    }

    pub fn set_script_bypass(&mut self, slot: u8, bypassed: bool) -> bool {
        self.script_bypassed
            .get_mut(usize::from(slot))
            .is_some_and(|c| {
                let ch = *c != bypassed;
                *c = bypassed;
                ch
            })
    }

    pub fn swap_group(&mut self, group: usize, replacement: &mut Option<Box<Group>>) -> bool {
        let (Some(dst), Some(src)) = (self.groups.get_mut(group), replacement.as_mut()) else {
            return false;
        };
        std::mem::swap(dst, src);
        dst.refresh_mod_mask();
        self.group_written(group);
        self.refresh_all(None);
        true
    }

    pub fn swap_script(&mut self, slot: u8, plan: &mut Arc<Plan>, vm: &mut Option<Vm>) -> bool {
        let idx = usize::from(slot);
        if !plan.accepts_script_swap(&self.plan, idx, &self.vms, vm.as_ref()) {
            return false;
        }
        let (Some(dst), Some(frames)) = (self.vms.get_mut(idx), self.co_frames.get_mut(idx)) else {
            return false;
        };
        let channel = plan.scripts.get(idx).and_then(|s| s.midi_channel);
        std::mem::swap(&mut self.plan, plan);
        self.group_slots.invalidate();
        std::mem::swap(dst, vm);
        frames.fill(None);
        // Fresh VMs can reuse the same coroutine IDs and wait epochs. No
        // callbacks from the retired machine may wake the new one.
        self.queue.retain(|work| {
            !matches!(*work,
                Work::Resume(s, ..) | Work::Listen { slot: s, .. } | Work::Async { slot: s, .. }
                if s == slot
            )
        });
        if let Some(timers) = self.timers.get_mut(idx) {
            *timers = [None; 2];
        }
        self.set_script_channel(slot, channel);
        self.transport.clear_listeners(idx);
        self.picked.retain(|(s, ..)| *s != slot);
        self.files.retain(|file| file.slot != slot);
        self.tick_waits.retain(|wait| wait.slot != slot);
        self.stop_waits.retain(|(s, ..)| *s != slot);
        self.async_subs.retain(|(_, s, _)| *s != i32::from(slot));
        if let Some(streak) = self.co_wait_streak.get_mut(idx) {
            streak.fill(0);
        }
        true
    }

    fn push_sync(&mut self, sync: ExternalSync) {
        for (slot, vm) in self.vms.iter_mut().enumerate() {
            if !self.script_bypassed.get(slot).copied().unwrap_or(false)
                && let Some(vm) = vm.as_mut()
            {
                vm.sync_external(sync);
            }
        }
    }

    fn effect_at_mut(&mut self, at: ir::RackAt, slot: u8) -> Option<&mut ir::Effect> {
        self.slot_at_mut(at, i32::from(slot))?.as_mut()
    }

    pub fn apply_live_edit(&mut self, edit: LiveEdit) -> bool {
        let (mut changed, touched_g, mut syncs, mut sn) =
            apply_group_live_edit(&mut self.groups, self.buses.len(), self.rate, edit);
        if let Some(g) = touched_g {
            self.group_written(g);
            self.refresh_all(None);
        } else if !changed {
            let mut push = |s: ExternalSync| {
                if let Some(slot) = syncs.get_mut(sn) {
                    *slot = Some(s);
                    sn += 1;
                }
            };
            changed = match edit {
                LiveEdit::InstrumentMix { gain, pan, tune } => {
                    self.instrument = crate::Level {
                        gain: gain.max(0.0),
                        pan: pan.clamp(-1.0, 1.0),
                        tune: tune.clamp(-36.0, 36.0),
                    };
                    self.refresh_all(None);
                    true
                }
                LiveEdit::BusMix { bus, gain, pan } => self.buses.get_mut(bus).is_some_and(|b| {
                    (b.gain, b.pan) = (gain.max(0.0), pan.clamp(-1.0, 1.0));
                    push(ExternalSync::Bus {
                        bus,
                        kind: 0,
                        value: f64::from(b.gain),
                    });
                    push(ExternalSync::Bus {
                        bus,
                        kind: 1,
                        value: f64::from(b.pan),
                    });
                    true
                }),
                LiveEdit::BusMute { bus, muted } => self.buses.get_mut(bus).is_some_and(|b| {
                    b.muted = muted;
                    push(ExternalSync::Bus {
                        bus,
                        kind: 2,
                        value: f64::from(u8::from(muted)),
                    });
                    true
                }),
                LiveEdit::BusSend { bus, send, level } => self
                    .buses
                    .get_mut(bus)
                    .and_then(|b| b.sends.get_mut(send))
                    .is_some_and(|s| {
                        s.level = level.max(0.0);
                        true
                    }),
                LiveEdit::EffectBypass { at, slot, .. }
                | LiveEdit::EffectParam { at, slot, .. } => {
                    let sync = match edit {
                        LiveEdit::EffectBypass { bypassed, .. } => {
                            self.effect_at_mut(at, slot).map(|e| {
                                e.bypass = bypassed;
                                let (rack, owner) = rack_at_code(at);
                                ExternalSync::EffectBypass {
                                    rack,
                                    owner,
                                    slot,
                                    bypassed,
                                }
                            })
                        }
                        LiveEdit::EffectParam { param, norm, .. } => self
                            .effect_at_mut(at, slot)
                            .and_then(|e| apply_effect_param_norm(e, param, norm))
                            .map(|phys| {
                                let (rack, owner) = rack_at_code(at);
                                ExternalSync::EffectParam {
                                    rack,
                                    owner,
                                    slot,
                                    param,
                                    value: f64::from(phys),
                                }
                            }),
                        _ => None,
                    };
                    if let Some(s) = sync {
                        push(s);
                        if let ir::RackAt::Group(g) = at {
                            self.group_written(g as usize);
                        }
                        self.refresh_all(None);
                    }
                    sync.is_some()
                }
                LiveEdit::ScriptBypass { slot, bypassed } => {
                    self.set_script_bypass(slot, bypassed);
                    true
                }
                _ => false,
            };
        }
        if changed {
            for s in syncs.into_iter().take(sn).flatten() {
                self.push_sync(s);
            }
            if !self.building && self.running.context.is_none() {
                self.fire_ui_update();
            }
        }
        changed
    }

    pub fn fill_edit_frame(&self, frame: &mut EditFrame) {
        frame.rate = self.rate.max(1);
        frame.active_voices = self.active_voices() as u32;
        frame.instrument = [
            self.instrument.gain,
            self.instrument.pan,
            self.instrument.tune as f32,
        ];
        frame.buses.clear();
        for b in self.buses.iter().take(frame.buses.capacity()) {
            let mut sends = [0.0; MAX_BUS_SENDS];
            let count = b.sends.len().min(MAX_BUS_SENDS);
            for (d, s) in sends.iter_mut().zip(b.sends.iter().take(count)) {
                *d = s.level;
            }
            frame.buses.push(EditBusLive {
                gain: b.gain,
                pan: b.pan,
                muted: b.muted,
                send_count: count as u8,
                sends,
            });
        }
        frame.groups.clear();
        for g in self.groups.iter().take(frame.groups.capacity()) {
            frame.groups.push(snapshot_group_live(g, 0, self.tempo));
        }
        // Single O(V) pass to count active voices per group (avoids O(G × V) RT scan).
        for v in self.voices.iter().take(self.live_end) {
            if v.voice.is_active()
                && let Some(z) = self.plan.zones.get(v.zone)
                && let Some(gl) = frame.groups.get_mut(z.group as usize)
            {
                gl.active_voices = gl.active_voices.saturating_add(1);
            }
        }
        frame.effects.clear();
        for (gi, g) in self.groups.iter().enumerate() {
            let active = self.group_chain.get(gi).copied().flatten();
            let index = active.or_else(|| self.group_private.get(gi).copied().flatten());
            let chain = index.and_then(|i| self.chains.get(usize::from(i)));
            let units = self.voice_units.get(gi).map_or(&[][..], AsRef::as_ref);
            kontra_racks::rack::push_group_edit_slots(frame, gi, &g.inserts, chain, units);
        }
        self.rack.push_edit_slots(frame, ir::RackAt::Inserts);
        for (s, sr) in self.sends.iter().enumerate().take(8) {
            sr.push_edit_slot(frame, ir::RackAt::Sends, s as u8, 0);
        }
        self.main.push_edit_slots(frame, ir::RackAt::Main);
        for (bi, b) in self.buses.iter().enumerate() {
            let at = if bi == 0 {
                ir::RackAt::MainBus
            } else {
                ir::RackAt::Bus((bi - 1) as u8)
            };
            b.rack.push_edit_slots(frame, at);
        }
        frame.mod_routes.clear();
        for (gi, g) in self.groups.iter().enumerate() {
            for (ri, m) in g.mods.iter().enumerate() {
                if frame.mod_routes.len() == frame.mod_routes.capacity() {
                    break;
                }
                frame.mod_routes.push(EditModLive {
                    group: gi as u16,
                    route: ri as u16,
                    depth: m.route.depth,
                    bypassed: m.bypass,
                });
            }
        }
        frame.scripts.clear();
        for (si, vm) in self.vms.iter().enumerate().take(frame.scripts.capacity()) {
            let (runs, faults) = vm.as_ref().map_or((0, 0), |v| {
                let f = v.faults();
                let c = f.divide_by_zero
                    + f.out_of_range
                    + f.stack_overflow
                    + f.loop_limits
                    + f.no_coroutine
                    + f.bad_code
                    + u64::from(!f.last_error.is_empty());
                (v.runs(), c.min(u64::from(u32::MAX)) as u32)
            });
            frame.scripts.push(EditScriptLive {
                slot: si as u8,
                bypassed: self.is_script_bypassed(si as u8),
                runs,
                faults,
                last_message: self.last_message,
            });
        }
        frame.filled = true;
    }
}
