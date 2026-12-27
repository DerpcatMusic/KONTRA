//! Script knobs: a 0..=1 setting through the translator's law into an
//! effect control or an LFO setting (`EnginePar::Knob`).

use kontra_ir as ir;

use std::sync::Arc;

use crate::{Engine, EnginePar, Plan};

impl Engine {
    /// `set_engine_par` of a knob using an explicit `script` knob table (used by
    /// both instrument scripts and cross-engine multi-script bridging).
    pub(crate) fn set_knob_with(
        &mut self,
        script: &crate::ScriptPlan,
        par: EnginePar,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let EnginePar::Knob(n) = par else {
            return false;
        };
        let x = value.clamp(0, 1_000_000) as f32 / 1e6;
        let n = self.row_with(script, n, group, slot);
        let Some((target, y)) = script
            .knobs
            .get(usize::from(n))
            .map(|(t, law)| (*t, law.eval(x)))
        else {
            return false;
        };
        if let ir::KnobTarget::Slot(knob) = target {
            return self.set_slot_knob(knob, y, group, slot, generic);
        }
        if let ir::KnobTarget::Impulse(knob) = target {
            return self.set_impulse_knob(knob, y, slot, generic);
        }
        let Some(at) = self.knob_mut(target, group, slot, generic) else {
            return false;
        };
        *at = if target == ir::KnobTarget::LfoSteps {
            y.round().max(1.0)
        } else {
            y
        };
        if target == ir::KnobTarget::Speed
            && let Ok(gi) = usize::try_from(group)
        {
            let live_end = self.live_end.min(self.voices.len());
            for s in self
                .voices
                .iter_mut()
                .take(live_end)
                .filter(|s| s.voice.is_active())
            {
                if self
                    .plan
                    .zones
                    .get(s.zone)
                    .is_some_and(|z| z.group as usize == gi)
                {
                    s.voice.set_speed(f64::from(y));
                }
            }
        }
        self.refresh_all(None);
        true
    }

    /// `get_engine_par` of knob `n` using an explicit `script` knob table.
    pub(crate) fn knob_with(
        &mut self,
        script: &crate::ScriptPlan,
        n: u16,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<i32> {
        let n = self.row_with(script, n, group, slot);
        let (target, law) = script.knobs.get(usize::from(n))?;
        if let ir::KnobTarget::Slot(knob) = *target {
            let x = self.slot_x(knob, group, slot, generic)?;
            return Some((law.invert(x) * 1e6).round() as i32);
        }
        let y = match *target {
            ir::KnobTarget::Impulse(knob) => self.impulse_knob(knob, slot, generic)?,
            _ => self.knob_val(*target, group, slot, generic)?,
        };
        Some((law.invert(y) * 1e6).round() as i32)
    }

    /// Row `n`, or the [`ir::KnobTarget::LfoSteps`] row after it when `n`
    /// sets the rate of a stepped LFO.
    pub(crate) fn row(&self, n: u16, group: i32, slot: i32) -> u16 {
        let Some(script) = self.plan.scripts.get(usize::from(self.running.slot)) else {
            return n;
        };
        self.row_with(script, n, group, slot)
    }

    fn row_with(&self, script: &crate::ScriptPlan, n: u16, group: i32, slot: i32) -> u16 {
        let next = n.saturating_add(1);
        let target = |k: u16| script.knobs.get(usize::from(k)).map(|r| r.0);
        if target(n) != Some(ir::KnobTarget::LfoRate)
            || target(next) != Some(ir::KnobTarget::LfoSteps)
        {
            return n;
        }
        let lfo = self.group_ref(group).and_then(|g| g.lfo(slot));
        match lfo.map(|l| l.rate) {
            Some(ir::Rate::Steps { .. }) => next,
            _ => n,
        }
    }

    /// Sets every field slot knob `knob` moves to its law at `x`.
    fn set_slot_knob(
        &mut self,
        knob: ir::SlotKnob,
        x: f32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let plan = Arc::clone(&self.plan);
        let Some(at) = rack_at(group, generic) else {
            return false;
        };
        if let Some(hit) = self.set_modelled(knob, x, at, group, slot, generic) {
            return hit;
        }
        let mut hit = false;
        for (field, law) in laws(&plan, self.own_laws(&plan, at, slot), knob, at, slot) {
            if let Some(e) = self.effect_mut(group, slot, generic)
                && field.set(e, law.eval(x))
            {
                hit = true;
            }
        }
        if hit {
            self.sync_filter_knob(&plan, at, slot, knob, x);
            self.refresh_all(None);
        }
        hit
    }

    fn filter_model_live(
        &mut self,
        plan: &Plan,
        at: ir::RackAt,
        slot: i32,
    ) -> Option<&mut kontra_behaviour::Positions> {
        let sn = u8::try_from(slot).ok()?;
        let m = plan.knob_model(at, sn, self.loaded_type(at, slot))?;
        (m.saved.len() == 6
            && m.knobs.as_ref()
                == [
                    ir::SlotKnob::Knob(0),
                    ir::SlotKnob::Knob(1),
                    ir::SlotKnob::Knob(2),
                ])
        .then(|| {
            self.behaviour
                .knobs
                .iter_mut()
                .find(|l| l.0 == at && l.1 == sn)
                .map(|(.., live)| live)
        })
        .flatten()
    }

    fn sync_filter_knob(
        &mut self,
        plan: &Plan,
        at: ir::RackAt,
        slot: i32,
        knob: ir::SlotKnob,
        x: f32,
    ) {
        let idx = match knob {
            ir::SlotKnob::Cutoff => 0,
            ir::SlotKnob::Resonance => 4,
            ir::SlotKnob::OutputGain | ir::SlotKnob::Input | ir::SlotKnob::BandGain(0) => 5,
            _ => return,
        };
        if let Some(cell) = self
            .filter_model_live(plan, at, slot)
            .and_then(|l| l.get_mut(idx))
        {
            *cell = x;
        }
    }

    /// The 0..=1 setting slot knob `knob` holds: its first field back
    /// through its law.
    fn slot_x(&mut self, knob: ir::SlotKnob, group: i32, slot: i32, generic: i32) -> Option<f32> {
        let plan = Arc::clone(&self.plan);
        let at = rack_at(group, generic)?;
        if let Some((_, k)) = self.modelled(&plan, knob, at, slot) {
            let mut live = self.behaviour.knobs.iter();
            let (.., live) = live.find(|l| l.0 == at && i32::from(l.1) == slot)?;
            return live.get(k).copied();
        }
        let (field, law) = laws(&plan, self.own_laws(&plan, at, slot), knob, at, slot).next()?;
        let y = field.value(self.effect_mut_untracked(group, slot, generic)?)?;
        Some(law.invert(y))
    }

    /// Moves `knob` of a slot whose knobs interact to `x` and rebuilds its
    /// effect from all its knobs; `None` when it has no such model.
    fn set_modelled(
        &mut self,
        knob: ir::SlotKnob,
        x: f32,
        at: ir::RackAt,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<bool> {
        let plan = Arc::clone(&self.plan);
        let (model, k) = self.modelled(&plan, knob, at, slot)?;
        let n = model.saved.len().min(ir::KnobModel::MAX);
        let mut params = [0.0f32; ir::KnobModel::MAX];
        {
            let live = self.behaviour.knobs.iter_mut();
            let (.., live) = live
                .into_iter()
                .find(|l| l.0 == at && i32::from(l.1) == slot)?;
            *live.get_mut(k)? = x;
            if let (Some(src), Some(dst)) = (live.get(..n), params.get_mut(..n)) {
                dst.copy_from_slice(src);
            } else {
                return Some(false);
            }
        }
        let Some(effect) = self.effect_mut(group, slot, generic) else {
            return Some(false);
        };
        let Some(mut built) = params.get(..n).and_then(|p| model.build_effect(p, effect)) else {
            return Some(false);
        };
        // Send FX slots are strictly wet-only in Kontakt (dry = 0.0).
        if matches!(at, ir::RackAt::Sends) {
            built.dry = 0.0;
        }
        *effect = built;
        self.refresh_all(None);
        Some(true)
    }

    /// [`kontra_vm::Action::EffectKnob`]: moves knob `knob_idx` of a placed
    /// modelled effect to `value` and rebuilds it in place through its
    /// registered [`ir::ModelId`].
    pub(crate) fn set_placed_knob(
        &mut self,
        at: i32,
        index: i32,
        slot: i32,
        knob_idx: i32,
        value: f32,
    ) -> bool {
        let Ok(knob_idx) = u8::try_from(knob_idx) else {
            return false;
        };
        let (group, generic) = crate::params::placed(at, index);
        let Some(rack) = rack_at(group, generic) else {
            return false;
        };
        self.set_modelled(
            ir::SlotKnob::Knob(knob_idx),
            value,
            rack,
            group,
            slot,
            generic,
        )
        .unwrap_or(false)
    }

    /// The knob model of slot `slot` of `at` (its loaded type's, else its
    /// saved one's) and the place of `knob` in it.
    fn modelled<'p>(
        &self,
        plan: &'p Plan,
        knob: ir::SlotKnob,
        at: ir::RackAt,
        slot: i32,
    ) -> Option<(&'p ir::KnobModel, usize)> {
        let model = plan.knob_model(at, u8::try_from(slot).ok()?, self.loaded_type(at, slot))?;
        Some((model, model.knobs.iter().position(|&k| k == knob)?))
    }

    /// The addressed slot's own laws: those of the shape it last switched
    /// to, else (exclusive, true) those of the type it was loaded with.
    fn own_laws<'p>(
        &self,
        plan: &'p Plan,
        at: ir::RackAt,
        slot: i32,
    ) -> Option<(&'p [OwnLaw], bool)> {
        let shape = shape_slot(plan, at, slot)
            .and_then(|n| self.behaviour.shapes.get(n).copied().flatten())
            .and_then(|on| plan.slot_shapes.shapes.get(usize::from(on)))
            .filter(|s| !s.laws.is_empty());
        if let Some(shape) = shape {
            return Some((&shape.laws, false));
        }
        let ty = self.loaded_type(at, slot)?;
        plan.slot_shapes
            .types
            .get(usize::from(ty))
            .map(|t| (&t.laws[..], true))
    }

    /// `set_engine_par` of a filter slot's shape `id`; false when the slot
    /// has no such shape. Cutoff and resonance keep their settings through
    /// the new shape's laws.
    pub(crate) fn set_shape(&mut self, id: i32, group: i32, slot: i32, generic: i32) -> bool {
        let plan = Arc::clone(&self.plan);
        let Some(at) = rack_at(group, generic) else {
            return false;
        };
        let shapes = &plan.slot_shapes.shapes;
        let (Some(at_slot), Some(n)) = (
            shape_slot(&plan, at, slot),
            shapes.iter().position(|s| s.id == id),
        ) else {
            return false;
        };
        let knobs = [ir::SlotKnob::Cutoff, ir::SlotKnob::Resonance];
        let settings = knobs.map(|k| self.slot_x(k, group, slot, generic));
        let Some(ir::EffectKind::Filter(f)) =
            self.effect_mut(group, slot, generic).map(|e| &mut e.kind)
        else {
            return false;
        };
        if let Some(shape) = shapes.get(n) {
            shape.apply(f);
        }
        if let Some(on) = self.behaviour.shapes.get_mut(at_slot) {
            *on = u16::try_from(n).ok();
        }
        if let Some(live) = self.filter_model_live(&plan, at, slot) {
            if let Some(k3) = live.get_mut(3) {
                *k3 = id as f32;
            }
            if matches!(id, 16 | 17 | 30..=41)
                && let Some(k2) = live.get_mut(2)
            {
                *k2 = 1.0;
            }
        }
        for (knob, x) in knobs.into_iter().zip(settings) {
            if let Some(x) = x {
                self.set_slot_knob(knob, x, group, slot, generic);
            }
        }
        self.refresh_all(None);
        true
    }

    /// Read-only knob value lookup; never calls [`Self::group_written`].
    fn knob_val(
        &mut self,
        target: ir::KnobTarget,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<f32> {
        match target {
            ir::KnobTarget::Effect(p) => p
                .slot_field_mut(self.effect_mut_untracked(group, slot, generic)?)
                .copied(),
            ir::KnobTarget::Slot(_) | ir::KnobTarget::Impulse(_) => None,
            ir::KnobTarget::Speed => self.group_ref(group)?.speed,
            ir::KnobTarget::LfoRate
            | ir::KnobTarget::LfoSteps
            | ir::KnobTarget::LfoWidth
            | ir::KnobTarget::LfoPhase
            | ir::KnobTarget::LfoWeight(_) => {
                let lfo = self.group_ref(group)?.lfo(slot)?;
                if target == ir::KnobTarget::LfoPhase {
                    return Some(lfo.phase);
                }
                match (target, &lfo.rate, &lfo.wave) {
                    (ir::KnobTarget::LfoRate, ir::Rate::Hz(hz), _) => Some(*hz),
                    (ir::KnobTarget::LfoSteps, ir::Rate::Steps { count, .. }, _) => Some(*count),
                    (
                        ir::KnobTarget::LfoWidth,
                        _,
                        ir::Wave::Square { width } | ir::Wave::Multi { width, .. },
                    ) => Some(*width),
                    (ir::KnobTarget::LfoWeight(w), _, ir::Wave::Multi { weights, .. }) => {
                        weights.get(usize::from(w)).copied()
                    }
                    _ => None,
                }
            }
        }
    }

    fn knob_mut(
        &mut self,
        target: ir::KnobTarget,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<&mut f32> {
        match target {
            ir::KnobTarget::Effect(p) => p.slot_field_mut(self.effect_mut(group, slot, generic)?),
            ir::KnobTarget::Slot(_) | ir::KnobTarget::Impulse(_) => None,
            ir::KnobTarget::Speed => self.group_mut(group)?.speed.as_mut(),
            ir::KnobTarget::LfoRate
            | ir::KnobTarget::LfoSteps
            | ir::KnobTarget::LfoWidth
            | ir::KnobTarget::LfoPhase
            | ir::KnobTarget::LfoWeight(_) => {
                let lfo = self.group_mut(group)?.lfo_mut(slot)?;
                if target == ir::KnobTarget::LfoPhase {
                    return Some(&mut lfo.phase);
                }
                match (target, &mut lfo.rate, &mut lfo.wave) {
                    (ir::KnobTarget::LfoRate, ir::Rate::Hz(hz), _) => Some(hz),
                    (ir::KnobTarget::LfoSteps, ir::Rate::Steps { count, .. }, _) => Some(count),
                    (
                        ir::KnobTarget::LfoWidth,
                        _,
                        ir::Wave::Square { width } | ir::Wave::Multi { width, .. },
                    ) => Some(width),
                    (ir::KnobTarget::LfoWeight(w), _, ir::Wave::Multi { weights, .. }) => {
                        weights.get_mut(usize::from(w))
                    }
                    _ => None,
                }
            }
        }
    }
}

/// The rack `group` and `generic` address, as `effect_mut` reads them.
pub(crate) fn rack_at(group: i32, generic: i32) -> Option<ir::RackAt> {
    kontra_plan::par_values::RackScheme::DEFAULT.rack_at(group, generic)
}

/// The fields slot knob `knob` of slot `slot` in `at` moves, with their
/// laws: `shape`'s when it has them, else the slot's.
type OwnLaw = (ir::SlotKnob, ir::EffectParam, ir::Law);

/// How `knob` moves slot `slot` of `at`: its `own` laws, else (unless they
/// are exclusive) the plan's.
fn laws<'p>(
    plan: &'p Plan,
    own: Option<(&'p [OwnLaw], bool)>,
    knob: ir::SlotKnob,
    at: ir::RackAt,
    slot: i32,
) -> impl Iterator<Item = (ir::EffectParam, &'p ir::Law)> {
    let exclusive = own.is_some_and(|o| o.1);
    let own = own.into_iter().flat_map(|o| o.0.iter());
    let own = own.filter(move |l| l.0 == knob);
    let has = exclusive || own.clone().next().is_some();
    let slots = plan
        .slot_laws
        .iter()
        .filter(move |l| !has && l.at == at && i32::from(l.slot) == slot && l.knob == knob);
    let own = own.map(|(_, f, l)| (*f, l));
    own.chain(slots.map(|l| (l.field, &l.law)))
}

/// The index of slot `slot` of `at` in [`ir::SlotShapes::slots`].
pub(crate) fn shape_slot(plan: &Plan, at: ir::RackAt, slot: i32) -> Option<usize> {
    let here = |&(a, s): &(ir::RackAt, u8)| a == at && i32::from(s) == slot;
    plan.slot_shapes.slots.iter().position(here)
}
