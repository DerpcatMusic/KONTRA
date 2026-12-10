//! Engine adapter for unified RT parameter edits, script bypass/hot-swap,
//! and zero-allocation [`EditFrame`] readback.

use std::sync::Arc;

use kontra_ir as ir;
pub use kontra_plan::edit::*;
use kontra_vm::{ExternalSync, Vm};

use crate::plan::Group;
use crate::{Engine, Plan};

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
        let Some(dst) = self.vms.get_mut(idx) else {
            return false;
        };
        std::mem::swap(&mut self.plan, plan);
        std::mem::swap(dst, vm);
        if let Some(frames) = self.co_frames.get_mut(idx) {
            frames.fill(None);
        }
        if let Some(b) = self.script_bypassed.get_mut(idx) {
            *b = false;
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
        let idx = usize::from(slot);
        match at {
            ir::RackAt::Group(g) => self
                .groups
                .get_mut(g as usize)?
                .inserts
                .get_mut(idx)?
                .as_mut(),
            ir::RackAt::Inserts => self.rack.slots.get_mut(idx)?.as_mut(),
            ir::RackAt::Sends => self.sends.get_mut(idx)?.slots.first_mut()?.as_mut(),
            ir::RackAt::Main => self.main.slots.get_mut(idx)?.as_mut(),
            ir::RackAt::MainBus => self.buses.first_mut()?.rack.slots.get_mut(idx)?.as_mut(),
            ir::RackAt::Bus(b) => self
                .buses
                .get_mut(usize::from(b).checked_add(1)?)?
                .rack
                .slots
                .get_mut(idx)?
                .as_mut(),
        }
    }

    pub fn apply_live_edit(&mut self, edit: LiveEdit) -> bool {
        let (mut changed, touched_g, mut syncs, mut sn) =
            apply_group_live_edit(&mut self.groups, self.buses.len(), self.rate, edit);
        if let Some(g) = touched_g {
            self.group_written(g);
            self.refresh_all(None);
        } else if !changed {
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
                    b.gain = gain.max(0.0);
                    b.pan = pan.clamp(-1.0, 1.0);
                    syncs[0] = Some(ExternalSync::Bus {
                        bus,
                        kind: 0,
                        value: f64::from(b.gain),
                    });
                    syncs[1] = Some(ExternalSync::Bus {
                        bus,
                        kind: 1,
                        value: f64::from(b.pan),
                    });
                    sn = 2;
                    true
                }),
                LiveEdit::BusMute { bus, muted } => self.buses.get_mut(bus).is_some_and(|b| {
                    b.muted = muted;
                    syncs[0] = Some(ExternalSync::Bus {
                        bus,
                        kind: 2,
                        value: if muted { 1.0 } else { 0.0 },
                    });
                    sn = 1;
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
                LiveEdit::EffectBypass { at, slot, bypassed } => {
                    let ok = self.effect_at_mut(at, slot).is_some_and(|e| {
                        e.bypass = bypassed;
                        true
                    });
                    if ok {
                        let (rack, owner) = rack_at_code(at);
                        syncs[0] = Some(ExternalSync::EffectBypass {
                            rack,
                            owner,
                            slot,
                            bypassed,
                        });
                        sn = 1;
                        if let ir::RackAt::Group(g) = at {
                            self.group_written(g as usize);
                        }
                        self.refresh_all(None);
                    }
                    ok
                }
                LiveEdit::EffectParam {
                    at,
                    slot,
                    param,
                    norm,
                } => {
                    let phys = self
                        .effect_at_mut(at, slot)
                        .and_then(|e| apply_effect_param_norm(e, param, norm));
                    if let Some(phys) = phys {
                        let (rack, owner) = rack_at_code(at);
                        syncs[0] = Some(ExternalSync::EffectParam {
                            rack,
                            owner,
                            slot,
                            param,
                            value: f64::from(phys),
                        });
                        sn = 1;
                        if let ir::RackAt::Group(g) = at {
                            self.group_written(g as usize);
                        }
                        self.refresh_all(None);
                        true
                    } else {
                        false
                    }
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
        for b in &self.buses {
            if frame.buses.len() == frame.buses.capacity() {
                break;
            }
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
        for (gi, g) in self.groups.iter().enumerate() {
            if frame.groups.len() == frame.groups.capacity() {
                break;
            }
            let active = self
                .voices
                .iter()
                .take(self.live_end)
                .filter(|v| {
                    v.voice.is_active()
                        && self
                            .plan
                            .zones
                            .get(v.zone)
                            .is_some_and(|z| z.group as usize == gi)
                })
                .count()
                .min(usize::from(u16::MAX)) as u16;
            frame
                .groups
                .push(snapshot_group_live(g, active, self.tempo));
        }
        frame.effects.clear();
        for (gi, g) in self.groups.iter().enumerate() {
            for (s, e) in g.inserts.iter().enumerate().take(8) {
                push_effect_slot(frame, ir::RackAt::Group(gi as u32), s as u8, e.as_ref());
            }
        }
        for (s, e) in self.rack.slots.iter().enumerate().take(8) {
            push_effect_slot(frame, ir::RackAt::Inserts, s as u8, e.as_ref());
        }
        for (s, sr) in self.sends.iter().enumerate().take(8) {
            push_effect_slot(
                frame,
                ir::RackAt::Sends,
                s as u8,
                sr.slots.first().and_then(Option::as_ref),
            );
        }
        for (s, e) in self.main.slots.iter().enumerate().take(8) {
            push_effect_slot(frame, ir::RackAt::Main, s as u8, e.as_ref());
        }
        for (bi, b) in self.buses.iter().enumerate() {
            let at = if bi == 0 {
                ir::RackAt::MainBus
            } else {
                ir::RackAt::Bus((bi - 1) as u8)
            };
            for (s, e) in b.rack.slots.iter().enumerate().take(8) {
                push_effect_slot(frame, at, s as u8, e.as_ref());
            }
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
        for (si, vm) in self.vms.iter().enumerate() {
            if frame.scripts.len() == frame.scripts.capacity() {
                break;
            }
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
                bypassed: self.script_bypassed.get(si).copied().unwrap_or(false),
                runs,
                faults,
                last_message: self.last_message,
            });
        }
        frame.filled = true;
    }
}
