//! What a script changes in the engine while it plays: modulation intensities,
//! envelope stages and controller values. Values arrive in normalized
//! `0..=1_000_000` units and are mapped through the script plan's parameter laws.

use kontra_behaviour::mod_pars::{
    get_amp_stage, get_mod_par, get_sym_group_par, group_held, group_held_at, in_unit, is_amp_slot,
    set_amp_stage, set_follower_par, set_glide_coef_unit, set_group_amp_envelope,
    set_group_envelope_point, set_group_lfo, set_lfo_delay_unit, set_mod_par, set_mod_subtype,
    set_route_depth_par, set_sym_group_par,
};
use kontra_ir as ir;
use kontra_plan::par_laws::{
    CUBE, SIGNED_CUBE, SQUARE, attack_shape, attack_x, routed_envelope, routed_index, setting,
    stage_point, stage_setting,
};
use kontra_plan::route_depth::{has_depth, signed};

use crate::plan::{Group, Holder, addressed};
use crate::{Engine, EnginePar, Kind, Level};

/// `$START_CRITERIA_CYCLE_ROUND_ROBIN`, the start mode that switches a
/// [`Group::cycling`] group on.
const CYCLE_ROUND_ROBIN: i32 = 3;

pub(crate) use kontra_plan::par_values::{BUS_OFFSET, LevelPar, RackScheme, effect_par, level_par};

impl Engine {
    /// What the running script's parameter id `id` changes.
    pub(crate) fn engine_par(&self, id: i32) -> Option<EnginePar> {
        self.script()?.module_pars.get(id)
    }

    /// A send level addressed to the send chain (generic 0) on the instrument
    /// moves its insert chain's Send Levels slot.
    pub(crate) fn send_generic(&self, par: i32, group: i32, generic: i32) -> i32 {
        let send = matches!(self.engine_par(par), Some(EnginePar::SendLevel(_)));
        if send && group < 0 && generic == 0 {
            1
        } else {
            generic
        }
    }

    /// Group `group`, if the instrument has it (read-only).
    pub(crate) fn group_ref(&self, group: i32) -> Option<&Group> {
        self.groups.get(usize::try_from(group).ok()?)
    }

    /// Group `group`, if the instrument has it.
    pub(crate) fn group_mut(&mut self, group: i32) -> Option<&mut Group> {
        self.groups.get_mut(usize::try_from(group).ok()?)
    }

    /// Whether `par` at this address names nothing here: a group, bus,
    /// slot, LFO, route or modulator the instrument lacks.
    pub(crate) fn absent(&self, par: i32, group: i32, slot: i32, generic: i32) -> bool {
        use Holder as H;
        let owner = self.script().and_then(|s| s.module_pars.owner(par));
        if let Some(owner) = owner
            && self
                .effect_type(group, slot, generic)
                .is_some_and(|ty| ty != owner)
        {
            return true;
        }
        let found = self.engine_par(par).zip(self.script());
        if let Some((EnginePar::Opaque(key) | EnginePar::GroupHeld { key, .. }, _)) = found
            && let Some(is_abs) =
                kontra_behaviour::engine_pars::is_special_absent(key, group, self.groups.len())
        {
            return is_abs;
        }
        match found.map(|(p, s)| (p, s.holder(p))) {
            Some(_) if usize::try_from(group).is_ok_and(|g| g >= self.groups.len()) => true,
            Some((_, H::Slot)) => !matches!(self.slot_ref(group, slot, generic), Some(Some(_))),
            Some((_, H::SlotKind)) => self.slot_ref(group, slot, generic).is_none(),
            Some((_, h @ (H::Lfo | H::Route | H::Mod))) => self
                .group_ref(group)
                .is_none_or(|g| g.lacks(h, slot, generic)),
            Some((_, H::Level)) => {
                group < 0 && generic >= BUS_OFFSET && self.bus_ref(group, generic).is_none()
            }
            Some((p, H::Group)) => {
                group < 0 && !matches!(p, EnginePar::Knob(_) | EnginePar::MidiChannel)
            }
            None => false,
        }
    }

    /// Read-only lookup of a group's insert slot, instrument rack, or bus rack.
    /// Never calls [`Self::group_written`].
    pub(crate) fn raw_slot_at_ref(&self, at: ir::RackAt, slot: i32) -> Option<&Option<ir::Effect>> {
        let idx = usize::try_from(slot).ok()?;
        let rack = match at {
            ir::RackAt::Group(g) => &self.groups.get(g as usize)?.inserts[..],
            ir::RackAt::Inserts => &self.rack.slots[..],
            ir::RackAt::Sends => return self.sends.get(idx)?.slots.first(),
            ir::RackAt::Main => &self.main.slots[..],
            ir::RackAt::MainBus => &self.buses.first()?.rack.slots[..],
            ir::RackAt::Bus(b) => &self.buses.get(usize::from(b).checked_add(1)?)?.rack.slots[..],
        };
        rack.get(idx)
    }

    pub(crate) fn slot_at_ref(&self, at: ir::RackAt, slot: i32) -> Option<&Option<ir::Effect>> {
        let epoch = self.recall_epoch;
        if let Some(pos) = self
            .staged_fx
            .iter()
            .position(|s| s.at == at && i32::from(s.slot) == slot && s.epoch == epoch)
        {
            return self.staged_fx.get(pos).map(|s| &s.effect);
        }
        self.raw_slot_at_ref(at, slot)
    }

    /// Read-only slot lookup through [`RackScheme::DEFAULT`]; never marks `group_moved`.
    pub(crate) fn slot_ref(
        &self,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<&Option<ir::Effect>> {
        let at = RackScheme::DEFAULT.rack_at(group, generic)?;
        self.slot_at_ref(at, slot)
    }

    /// Read-only effect lookup; never marks `group_moved`.
    pub(crate) fn effect_ref(&self, group: i32, slot: i32, generic: i32) -> Option<&ir::Effect> {
        self.slot_ref(group, slot, generic)?.as_ref()
    }

    /// Mutable effect borrow for read-only IR accessors (`EffectParam::value` /
    /// `slot_field_mut`) that do not modify the slot and must NOT mark `group_moved`.
    pub(crate) fn effect_mut_untracked(
        &mut self,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<&mut ir::Effect> {
        let at = RackScheme::DEFAULT.rack_at(group, generic)?;
        self.slot_at_mut(at, slot)?.as_mut()
    }

    /// A group's insert slot, the instrument's insert/send/main rack, or a bus rack.
    pub(crate) fn effect_mut(
        &mut self,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<&mut ir::Effect> {
        self.slot_mut(group, slot, generic)?.as_mut()
    }

    pub(crate) fn raw_slot_at_mut(
        &mut self,
        at: ir::RackAt,
        slot: i32,
    ) -> Option<&mut Option<ir::Effect>> {
        let idx = usize::try_from(slot).ok()?;
        let rack = match at {
            ir::RackAt::Group(g) => &mut self.groups.get_mut(g as usize)?.inserts[..],
            ir::RackAt::Inserts => &mut self.rack.slots[..],
            ir::RackAt::Sends => return self.sends.get_mut(idx)?.slots.first_mut(),
            ir::RackAt::Main => &mut self.main.slots[..],
            ir::RackAt::MainBus => &mut self.buses.first_mut()?.rack.slots[..],
            ir::RackAt::Bus(b) => {
                &mut self
                    .buses
                    .get_mut(usize::from(b).checked_add(1)?)?
                    .rack
                    .slots[..]
            }
        };
        rack.get_mut(idx)
    }

    pub(crate) fn slot_at_mut(
        &mut self,
        at: ir::RackAt,
        slot: i32,
    ) -> Option<&mut Option<ir::Effect>> {
        let epoch = self.recall_epoch;
        if let Some(pos) = self
            .staged_fx
            .iter()
            .position(|s| s.at == at && i32::from(s.slot) == slot && s.epoch == epoch)
        {
            return self.staged_fx.get_mut(pos).map(|s| &mut s.effect);
        }
        self.raw_slot_at_mut(at, slot)
    }

    /// The addressed slot, empty or not, resolved through [`RackScheme::DEFAULT`].
    pub(crate) fn slot_mut(
        &mut self,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<&mut Option<ir::Effect>> {
        let at = RackScheme::DEFAULT.rack_at(group, generic)?;
        if let ir::RackAt::Group(g) = at {
            self.group_written(g as usize);
        }
        self.slot_at_mut(at, slot)
    }

    /// Keeps `value` for held control `name` ([`ir::held_key`]) of the addressed slot.
    fn hold(&mut self, name: u32, value: i32, group: i32, slot: i32, generic: i32) -> bool {
        let Some((at, slot)) = slot_at(group, slot, generic) else {
            return false;
        };
        let held = &mut self.behaviour.held;
        if let Some(h) = held
            .iter_mut()
            .find(|h| (h.0, h.1, h.2) == (at, slot, name))
        {
            h.3 = value;
        } else if held.len() < held.capacity() {
            held.push((at, slot, name, value));
        } else {
            return false;
        }
        true
    }

    fn set_effect(
        &mut self,
        par: EnginePar,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let Some(which) = effect_par(par) else {
            return false;
        };
        let raw = f64::from(value.clamp(0, 1_000_000));
        let set = self
            .effect_mut(group, slot, generic)
            .is_some_and(|e| which.set(e, raw));
        if set {
            self.refresh_all(None);
        }
        set
    }

    pub(crate) fn set_effect_bypass(&mut self, at: i32, index: i32, slot: i32, on: bool) {
        if let Some(e) = self.placed_effect(at, index, slot)
            && e.bypass != on
        {
            e.bypass = on;
            self.refresh_all(None);
        }
    }

    pub(crate) fn set_effect_gain(&mut self, at: i32, index: i32, slot: i32, gain: f32) {
        if let Some(ir::Effect {
            kind: ir::EffectKind::Gain(g),
            ..
        }) = self.placed_effect(at, index, slot)
        {
            *g = gain.max(0.0);
        }
    }

    pub(crate) fn set_effect_field(
        &mut self,
        at: i32,
        index: i32,
        slot: i32,
        code: i32,
        value: f32,
    ) {
        if let Some(param) = u16::try_from(code)
            .ok()
            .and_then(ir::EffectParam::from_code)
            && let Some(e) = self.placed_effect(at, index, slot)
            && param.set(e, value)
        {
            self.refresh_all(None);
        }
    }

    fn placed_effect(&mut self, at: i32, index: i32, slot: i32) -> Option<&mut ir::Effect> {
        let (group, generic) = placed(at, index);
        self.effect_mut(group, slot, generic)
    }

    pub(crate) fn set_placed_impulse_knob(
        &mut self,
        at: i32,
        index: i32,
        slot: i32,
        code: i32,
        y: f32,
    ) -> bool {
        let (knob, y) = match code {
            1 => (ir::ImpulseKnob::Length, y.clamp(0.0, 1.0)),
            2 => (ir::ImpulseKnob::PredelayMs, y.clamp(0.0, 1000.0)),
            _ => return false,
        };
        matches!(placed(at, index), (-1, generic) if self.set_impulse_knob(knob, y, slot, generic))
    }

    pub(crate) fn load_placed_impulse(
        &mut self,
        name: &str,
        at: i32,
        index: i32,
        slot: i32,
    ) -> Option<i32> {
        match placed(at, index) {
            (-1, generic) => self.load_ir_sample(name, slot, generic),
            _ => None,
        }
    }

    fn level_ref(&self, group: i32, generic: i32) -> Option<&Level> {
        match usize::try_from(group) {
            Ok(g) => self.groups.get(g).map(|g| &g.level),
            Err(_) if generic == -1 => Some(&self.instrument),
            Err(_) => None,
        }
    }

    fn level_mut(&mut self, group: i32, generic: i32) -> Option<&mut Level> {
        match usize::try_from(group) {
            Ok(g) => self.groups.get_mut(g).map(|g| &mut g.level),
            Err(_) if generic == -1 => Some(&mut self.instrument),
            Err(_) => None,
        }
    }

    pub(crate) fn reverb_value(&self, par: EnginePar, raw: i32) -> Option<(ir::ReverbPar, f32)> {
        Self::reverb_value_with(self.script()?, par, raw)
    }

    fn reverb_value_with(
        script: &crate::ScriptPlan,
        par: EnginePar,
        raw: i32,
    ) -> Option<(ir::ReverbPar, f32)> {
        let EnginePar::Reverb(which) = par else {
            return None;
        };
        let law = script.reverb_laws.get(which);
        Some((which, law.eval(raw.clamp(0, 1_000_000) as f32 / 1e6)))
    }

    fn set_reverb_with(
        &mut self,
        script: &crate::ScriptPlan,
        par: EnginePar,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let Some((which, value)) = Self::reverb_value_with(script, par, value) else {
            return false;
        };
        if let Some(ir::EffectKind::Reverb(r)) =
            self.effect_mut(group, slot, generic).map(|e| &mut e.kind)
        {
            r.set_control(which, value);
            true
        } else {
            false
        }
    }

    fn get_reverb_with(
        &self,
        script: &crate::ScriptPlan,
        which: ir::ReverbPar,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<i32> {
        let ir::EffectKind::Reverb(reverb) = &self.effect_ref(group, slot, generic)?.kind else {
            return None;
        };
        let physical = f64::from(reverb.control(which));
        let value = script.reverb_laws.get(which).inverse_f64(physical)?;
        value
            .is_finite()
            .then(|| (value * 1e6).round().clamp(0.0, 1e6) as i32)
    }

    pub(crate) fn set_group_level(&mut self, action: kontra_vm::Action, group: i32, value: i32) {
        let Some(level) = self.group_mut(group).map(|g| &mut g.level) else {
            return;
        };
        match action {
            kontra_vm::Action::GroupVolume if value <= -200_000 => level.gain = 0.0,
            kontra_vm::Action::GroupVolume => {
                level.gain = ir::common::MILLIBEL_GAIN.eval_unclamped(value as f32);
            }
            kontra_vm::Action::GroupPan => level.pan = (value as f32 / 1000.0).clamp(-1.0, 1.0),
            kontra_vm::Action::GroupTune => level.tune = f64::from(value) / 100_000.0,
            _ => return,
        }
        self.refresh_all(None);
    }

    fn set_level(&mut self, par: EnginePar, value: i32, group: i32, generic: i32) -> bool {
        let Some(which) = level_par(par) else {
            return false;
        };
        let raw = f64::from(value.clamp(0, 1_000_000));
        if let Some(b) = self.bus_mut(group, generic) {
            let mut level = Level::panned(b.gain, b.pan);
            which.set(&mut level, raw);
            (b.gain, b.pan) = (level.gain, level.pan);
            return !matches!(which, LevelPar::Tune);
        }
        let Some(level) = self.level_mut(group, generic) else {
            return false;
        };
        which.set(level, raw);
        self.refresh_all(None);
        true
    }

    fn bus_ref(&self, group: i32, generic: i32) -> Option<&crate::BusState> {
        if group >= 0 || generic < BUS_OFFSET {
            return None;
        }
        self.buses
            .get(usize::try_from(generic - (BUS_OFFSET - 1)).ok()?)
    }

    fn bus_mut(&mut self, group: i32, generic: i32) -> Option<&mut crate::BusState> {
        if group >= 0 || generic < BUS_OFFSET {
            return None;
        }
        self.buses
            .get_mut(usize::try_from(generic - (BUS_OFFSET - 1)).ok()?)
    }

    /// Answers `get_engine_par(par, group, slot)` for what [`Engine::set_engine_par`] sets.
    pub(crate) fn get_engine_par(
        &mut self,
        par: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<i32> {
        let generic = self.send_generic(par, group, generic);
        if self.absent(par, group, slot, generic) {
            return Some(0);
        }
        let par = self.engine_par(par)?;
        self.get_resolved_engine_par_with(None, par, group, slot, generic)
    }

    /// Directly reads a pre-resolved [`EnginePar`] using an explicit caller `script`
    /// table for knob-law, reverb, and modulation lookups.
    pub fn get_resolved_engine_par_with(
        &mut self,
        script: Option<&crate::ScriptPlan>,
        par: EnginePar,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<i32> {
        let generic = if matches!(par, EnginePar::SendLevel(_)) && group < 0 && generic == 0 {
            1
        } else {
            generic
        };
        let plan = std::sync::Arc::clone(&self.plan);
        let active_script = script.or_else(|| plan.scripts.get(usize::from(self.running.slot)));
        match par {
            EnginePar::Opaque(name) => {
                if let Some(v) = self.get_special_par(name, group, slot, generic) {
                    return Some(v);
                }
                let (at, slot) = slot_at(group, slot, generic)?;
                return self
                    .behaviour
                    .held
                    .iter()
                    .find(|h| (h.0, h.1, h.2) == (at, slot, name))
                    .map(|h| h.3);
            }
            EnginePar::GroupHeld { key, .. } => {
                if let Some(v) = self.get_special_par(key, group, slot, generic) {
                    return Some(v);
                }
                let held = &self.group_ref(group)?.held;
                return Some(group_held(held, key, slot).map_or(0, |h| h.2));
            }
            EnginePar::Source(sp) => {
                return Some(kontra_behaviour::source_mode::source_par_get(
                    &self.group_ref(group)?.held,
                    sp,
                ));
            }
            EnginePar::StartCriteria(sc) => {
                let g = usize::try_from(group).ok()?;
                return self.extras.get_start_criterion(
                    g,
                    slot,
                    sc,
                    self.groups.get(g).map(|gr| gr.held.as_slice()),
                );
            }
            EnginePar::VoiceGroup => {
                let g = usize::try_from(group).ok()?;
                if let Some(vg) = self.group_voice_group.get(g).copied().flatten() {
                    return Some(vg);
                }
                let key = kontra_behaviour::source_mode::KEY_VOICE_GROUP;
                if let Some(h) = self
                    .groups
                    .get(g)
                    .and_then(|gr| group_held(&gr.held, key, slot))
                {
                    return Some(h.2);
                }
                return Some(
                    self.plan
                        .zones
                        .iter()
                        .find(|z| z.group as usize == g)
                        .and_then(|z| z.voice_group.map(|v| v as i32))
                        .unwrap_or(-1),
                );
            }
            EnginePar::PostFxSlot => {
                let g = self.group_ref(group)?;
                let key = kontra_behaviour::source_mode::KEY_POST_FX_SLOT;
                return Some(group_held(&g.held, key, slot).map_or_else(
                    || {
                        if g.amp_split == u8::MAX {
                            0
                        } else {
                            i32::from(g.amp_split)
                        }
                    },
                    |h| h.2,
                ));
            }
            EnginePar::MidiChannel => {
                if let Some(g) = usize::try_from(group)
                    .ok()
                    .and_then(|gi| self.groups.get(gi))
                {
                    return Some(g.midi_channel.map_or(-1, i32::from));
                }
                let s = self.script_at(slot);
                return Some(self.script_channel(s).map_or(-1, i32::from));
            }
            EnginePar::AuxLevel(ch) => {
                let g = self.extras.aux_levels.get(usize::from(ch)).copied()?;
                let x = kontra_plan::par_laws::cube_root(g).clamp(0.0, 1.0);
                return Some((x * 1e6).round() as i32);
            }
            EnginePar::SpeedUnit => {
                let g = usize::try_from(group).ok()?;
                return Some(i32::from(
                    self.extras.group_speed_unit.get(g).copied().unwrap_or(0),
                ));
            }
            EnginePar::GroupDynamics => {
                let g = usize::try_from(group).ok()?;
                let d = self
                    .extras
                    .group_dynamics
                    .get(g)
                    .copied()
                    .flatten()
                    .unwrap_or(0.0);
                return Some((d.clamp(0.0, 1.0) * 1e6).round() as i32);
            }
            EnginePar::OutputChannel => return self.output_channel(group, generic),
            EnginePar::Knob(n) => {
                return active_script.and_then(|s| self.knob_with(s, n, group, slot, generic));
            }
            EnginePar::EffectSubtype => return self.subtype(group, slot, generic),
            EnginePar::SlotKind => return self.effect_type(group, slot, generic),
            EnginePar::Reverb(which) => {
                return active_script
                    .and_then(|s| self.get_reverb_with(s, which, group, slot, generic));
            }
            _ => {}
        }
        if let Some(which) = effect_par(par) {
            let e = self.effect_ref(group, slot, generic)?;
            return Some(which.get(e)?.round().clamp(0.0, 1e6) as i32);
        }
        if let Some(which) = level_par(par) {
            let level = match self.bus_ref(group, generic) {
                Some(_) if matches!(which, LevelPar::Tune) => return None,
                Some(b) => Level::panned(b.gain, b.pan),
                None => *self.level_ref(group, generic)?,
            };
            return Some(which.get(&level).round().clamp(0.0, 1e6) as i32);
        }
        let g = self.groups.get(usize::try_from(group).ok()?)?;
        if let (Some((i, stage)), Some(e)) = (stage_point(par), routed_envelope(g, slot)) {
            if !e.stages {
                return Some(0);
            }
            let p = e.points.get(i)?;
            let x = match par {
                EnginePar::Sustain => setting(&CUBE, f64::from(p.level)),
                EnginePar::AttackCurve => attack_x(p.curve),
                _ => stage_setting(&stage, f64::from(p.ms)),
            };
            return Some((x * 1e6).round() as i32);
        }
        if let EnginePar::Wavetable(v) = par {
            let mut r = g.wavetable?;
            return Some(
                (f64::from(*crate::voice_gain::table_value(&mut r, v)?) * 1e6).round() as i32,
            );
        }
        if let Some(val) = get_sym_group_par(g, par, slot) {
            return Some(val);
        }
        let route = || {
            g.mods
                .iter()
                .find(|m| addressed(m, slot, generic))
                .and_then(|m| signed(&m.route))
                .or_else(|| {
                    let r = g.routes.iter().find(|r| i32::from(r.slot) == slot)?;
                    r.depths.get(usize::try_from(generic.max(0)).ok()?).copied()
                })
        };
        let x = match par {
            EnginePar::ModOscKind => {
                let kind = g.wavetable?.modosc.kind;
                return i32::try_from(
                    active_script?
                        .mod_kinds
                        .iter()
                        .position(|k| *k == Some(kind))?,
                )
                .ok();
            }
            EnginePar::WarpMode(n) => {
                let w = g.wavetable?.warps.get(usize::from(n)).copied()?;
                return i32::try_from(
                    active_script?
                        .warp_modes
                        .iter()
                        .position(|m| *m == Some((w.shape, w.shaper)))?,
                )
                .ok();
            }
            EnginePar::LfoUnit => {
                let rate = g.lfo(slot)?.rate;
                let same = |u: &Option<ir::Rate>| match (u, rate) {
                    (Some(ir::Rate::Hz(_)), ir::Rate::Hz(_)) => true,
                    (Some(ir::Rate::Steps { beats: a, .. }), ir::Rate::Steps { beats: b, .. }) => {
                        (a - b).abs() < 1e-4
                    }
                    _ => false,
                };
                return active_script?
                    .lfo_units
                    .iter()
                    .position(same)
                    .and_then(|n| i32::try_from(n).ok());
            }
            EnginePar::ReleaseTrigger => return Some(i32::from(g.release_trigger)),
            EnginePar::RouteIntensity => setting(&SQUARE, f64::from(route()?.abs())),
            EnginePar::RouteDepth => setting(&SIGNED_CUBE, f64::from(route()?)),
            _ => match get_amp_stage(&g.envelope, par, self.rate) {
                Some(v) => v,
                None => return get_mod_par(g, par, slot, generic),
            },
        };
        Some((x * 1e6).round() as i32)
    }

    pub(crate) fn set_route_amount(&mut self, key: i32, micros: i32) {
        let v = micros as f32 / 1e6;
        let (mut one, mut many) = (None, false);
        for (g, m) in self.route_tags.of(key) {
            let Some(m) = self.groups.get_mut(g).and_then(|g| g.mods.get_mut(m)) else {
                continue;
            };
            let mut r = m.route;
            let set = match r.target {
                ir::ParamAddr::Pitch => {
                    r.span = v;
                    true
                }
                ir::ParamAddr::EqBandGain { .. }
                | ir::ParamAddr::EffectParam { .. }
                | ir::ParamAddr::LoopShift { .. }
                | ir::ParamAddr::LfoParam {
                    param: ir::LfoParam::Phase,
                    ..
                } => false,
                _ if has_depth(&r) => {
                    r.depth = v;
                    true
                }
                _ => false,
            };
            m.route = r;
            if set {
                many |= one.is_some_and(|o| o != g);
                one = Some(g);
            }
        }
        if let Some(g) = one {
            self.routes_moved = Some(match self.routes_moved {
                Some((first, others)) => (first, others || many || first != g),
                None => (g, many),
            });
        }
    }

    pub(crate) fn refresh_moved_routes(&mut self) {
        match self.routes_moved.take() {
            Some((_, true)) => self.refresh_all(None),
            Some((g, false)) => self.refresh_group_voices(g),
            None => {}
        }
    }

    /// Applies `set_engine_par(par, value, group, slot)`. Returns whether it changed engine state.
    pub(crate) fn set_engine_par(
        &mut self,
        par: i32,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let generic = self.send_generic(par, group, generic);
        if self.absent(par, group, slot, generic)
            || !self
                .script()
                .is_none_or(|s| s.module_pars.takes(par, value))
        {
            return false;
        }
        let Some(par) = self.engine_par(par) else {
            return false;
        };
        self.apply_resolved_engine_par(None, par, value, group, slot, generic)
    }

    fn apply_resolved_engine_par(
        &mut self,
        script: Option<&crate::ScriptPlan>,
        par: EnginePar,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let generic = if matches!(par, EnginePar::SendLevel(_)) && group < 0 && generic == 0 {
            1
        } else {
            generic
        };
        match par {
            EnginePar::Opaque(name) => {
                if let Some(handled) = self.set_special_par(name, value, group, slot, generic) {
                    return handled;
                }
                return self.hold(name, value, group, slot, generic);
            }
            EnginePar::GroupHeld { key, set } => {
                if set != ir::HeldSet::Drop
                    && let Some(handled) = self.set_special_par(key, value, group, slot, generic)
                {
                    return handled;
                }
                let held = self.group_mut(group).and_then(|g| {
                    let at = g.held.iter().position(|h| group_held_at(h, key, slot))?;
                    g.held.get_mut(at)
                });
                if let (Some(h), Some(v)) = (held, set.apply(value)) {
                    h.2 = v;
                    if kontra_behaviour::source_mode::is_source_mode_key(key)
                        && let Ok(gi) = usize::try_from(group)
                        && let Some(g) = self.groups.get(gi)
                    {
                        for s in self
                            .voices
                            .iter_mut()
                            .take(self.live_end)
                            .filter(|s| s.voice.is_active())
                        {
                            if let Some(z) = self
                                .plan
                                .zones
                                .get(s.zone)
                                .filter(|z| z.group as usize == gi)
                            {
                                kontra_behaviour::source_mode::attach_group_mode_with_mods(
                                    &mut s.voice,
                                    self.rate,
                                    z.region.start,
                                    z.region.end,
                                    &g.held,
                                    Some(z.slot),
                                    None,
                                    f64::from(self.tempo),
                                    true,
                                    z.region.reverse,
                                    Default::default(),
                                );
                            }
                        }
                    }
                }
                return true;
            }
            EnginePar::Source(sp) => {
                let Ok(gi) = usize::try_from(group) else {
                    return false;
                };
                let Some(g) = self.groups.get_mut(gi) else {
                    return false;
                };
                let orig = self
                    .plan
                    .groups
                    .get(gi)
                    .map_or(&[][..], |pg| pg.held.as_slice());
                kontra_behaviour::source_mode::source_par_set(&mut g.held, orig, sp, value);
                if let Some(g) = self.groups.get(gi) {
                    let unit = self.extras.group_speed_unit.get(gi).copied().unwrap_or(0);
                    for s in self.voices.iter_mut().take(self.live_end).filter(|s| {
                        s.voice.is_active()
                            && !s
                                .note
                                .is_some_and(|nr| self.extras.is_no_machine_event(nr.event_id()))
                    }) {
                        if let Some(z) = self
                            .plan
                            .zones
                            .get(s.zone)
                            .filter(|z| z.group as usize == gi)
                        {
                            let mut deltas =
                                kontra_behaviour::source_mode::SourceModDeltas::default();
                            kontra_behaviour::source_mode::apply_speed_unit(
                                &mut deltas,
                                unit,
                                f64::from(self.tempo),
                                z.region.end.saturating_sub(z.region.start),
                                self.rate,
                            );
                            kontra_behaviour::source_mode::attach_group_mode_with_mods(
                                &mut s.voice,
                                self.rate,
                                z.region.start,
                                z.region.end,
                                &g.held,
                                Some(z.slot),
                                None,
                                f64::from(self.tempo),
                                true,
                                z.region.reverse,
                                deltas,
                            );
                        }
                    }
                }
                return true;
            }
            EnginePar::StartCriteria(sc) => {
                let Ok(gi) = usize::try_from(group) else {
                    return false;
                };
                // The group keeps its own start rules: this only switches them.
                if sc == ir::StartCriteriaPar::Mode
                    && slot == 0
                    && let Some(g) = self.groups.get_mut(gi).filter(|g| g.cycling.is_some())
                {
                    g.cycling = Some(value == CYCLE_ROUND_ROBIN);
                    let key = kontra_behaviour::start_criteria::start_criteria_key(sc);
                    if let Some(h) = g.held.iter_mut().find(|h| group_held_at(h, key, slot)) {
                        h.2 = value;
                    }
                    if let Some(([first, ..], _)) = self.extras.group_start_criteria.get_mut(gi) {
                        first.set(sc, value);
                    }
                    return true;
                }
                let orig = self.groups.get(gi).map_or(&[][..], |g| g.held.as_slice());
                return self.extras.set_start_criterion(gi, slot, sc, value, orig);
            }
            EnginePar::VoiceGroup => {
                let Some(v) = usize::try_from(group)
                    .ok()
                    .and_then(|g| self.group_voice_group.get_mut(g))
                else {
                    return false;
                };
                *v = Some(value);
                return true;
            }
            EnginePar::PostFxSlot => {
                let Some(g) = self.group_mut(group) else {
                    return false;
                };
                if group_held(
                    &g.held,
                    kontra_behaviour::source_mode::KEY_POST_FX_SLOT,
                    slot,
                )
                .is_some()
                {
                    return true;
                }
                g.amp_split = value.clamp(0, 8) as u8;
                self.refresh_all(None);
                return true;
            }
            EnginePar::MidiChannel => {
                if let Some(g) = usize::try_from(group)
                    .ok()
                    .and_then(|gi| self.groups.get_mut(gi))
                {
                    g.midi_channel = u8::try_from(value).ok().filter(|&c| c < 64);
                } else {
                    let s = self.script_at(slot);
                    self.set_script_channel(s, u8::try_from(value).ok().filter(|&c| c < 64));
                }
                return true;
            }
            EnginePar::AuxLevel(ch) => {
                let idx = usize::from(ch);
                let (Some(lv), Some(flag)) = (
                    self.extras.aux_levels.get_mut(idx),
                    self.extras.aux_level_set.get_mut(idx),
                ) else {
                    return false;
                };
                let x = f64::from(value.clamp(0, 1_000_000)) * 1e-6;
                *lv = kontra_plan::par_laws::CUBE.eval_f64(x) as f32;
                *flag = true;
                return true;
            }
            EnginePar::SpeedUnit => {
                let Some(gi) = usize::try_from(group).ok() else {
                    return false;
                };
                let Some(u) = self.extras.group_speed_unit.get_mut(gi) else {
                    return false;
                };
                *u = value.clamp(0, 22) as u8;
                if let Some(d) = self.extras.group_speed_unit_dirty.get_mut(gi) {
                    *d = true;
                }
                self.refresh_all(None);
                if let Some(d) = self.extras.group_speed_unit_dirty.get_mut(gi) {
                    *d = false;
                }
                return true;
            }
            EnginePar::GroupDynamics => {
                let Some(d) = usize::try_from(group)
                    .ok()
                    .and_then(|gi| self.extras.group_dynamics.get_mut(gi))
                else {
                    return false;
                };
                *d = Some((value.clamp(0, 1_000_000) as f32) * 1e-6);
                self.refresh_all(None);
                return true;
            }
            EnginePar::OutputChannel => return self.set_output_channel(value, group, generic),
            _ => {}
        }
        let plan = std::sync::Arc::clone(&self.plan);
        let active_script = script.or_else(|| plan.scripts.get(usize::from(self.running.slot)));
        if self.set_level(par, value, group, generic)
            || active_script
                .is_some_and(|s| self.set_knob_with(s, par, value, group, slot, generic))
            || (par == EnginePar::EffectSubtype && self.set_shape(value, group, slot, generic))
            || self.set_effect(par, value, group, slot, generic)
            || active_script
                .is_some_and(|s| self.set_reverb_with(s, par, value, group, slot, generic))
            || (par == EnginePar::ReverbNetwork
                && active_script
                    .is_some_and(|s| self.set_reverb_network_with(s, value, group, slot, generic)))
        {
            return true;
        }
        let x = f64::from(value.clamp(0, 1_000_000)) / 1e6;
        let idx = usize::try_from(value).ok();
        let needs_unit = matches!(
            par,
            EnginePar::LfoUnit | EnginePar::LfoDelayUnit | EnginePar::GlideCoefUnit
        ) || par.env_unit_index().is_some();
        let unit = needs_unit
            .then(|| active_script.zip(idx)?.0.lfo_units.get(idx?)?.to_owned())
            .flatten();
        let mode = matches!(par, EnginePar::WarpMode(_))
            .then(|| active_script.zip(idx)?.0.warp_modes.get(idx?)?.to_owned())
            .flatten();
        let kind = (par == EnginePar::ModOscKind)
            .then(|| active_script.zip(idx)?.0.mod_kinds.get(idx?)?.to_owned())
            .flatten();
        let tempo = self.tempo;
        let Some(g) = self.group_mut(group) else {
            return false;
        };
        let set = if let EnginePar::Wavetable(v) = par {
            g.wavetable
                .as_mut()
                .and_then(|r| crate::voice_gain::table_value(r, v))
                .map(|r| *r = x as f32)
                .is_some()
        } else if let Some(handled) = set_sym_group_par(g, par, slot, value, x) {
            handled
        } else {
            match par {
                EnginePar::RouteIntensity | EnginePar::RouteDepth => {
                    set_route_depth_par(g, par, x, slot, generic)
                }
                EnginePar::ModOscKind => g
                    .wavetable
                    .as_mut()
                    .zip(kind)
                    .map(|(t, k)| t.modosc.kind = k)
                    .is_some(),
                EnginePar::WarpMode(n) => g
                    .wavetable
                    .as_mut()
                    .and_then(|t| t.warps.get_mut(usize::from(n)))
                    .zip(mode)
                    .map(|(w, (shape, shaper))| (w.shape, w.shaper) = (shape, shaper))
                    .is_some(),
                EnginePar::LfoUnit => match (unit, g.lfo_mut(slot)) {
                    (Some(unit), Some(l)) => {
                        l.rate = in_unit(l.rate, unit, tempo);
                        true
                    }
                    _ => false,
                },
                EnginePar::LfoDelayUnit => set_lfo_delay_unit(g, slot, value, unit, tempo),
                EnginePar::GlideCoefUnit => set_glide_coef_unit(g, value, unit, tempo),
                EnginePar::IntModType => true,
                EnginePar::IntModSubtype => {
                    set_mod_subtype(g, slot, value, routed_index(g, slot), is_amp_slot(g, slot))
                }
                _ => return self.set_mod_or_envelope(par, value, x, unit, group, slot, generic),
            }
        };
        if set && let Ok(g) = u32::try_from(group) {
            self.refresh_group_voices(g as usize);
        }
        set
    }

    fn output_channel(&self, group: i32, generic: i32) -> Option<i32> {
        let Ok(g) = usize::try_from(group) else {
            let b = generic
                .checked_sub(BUS_OFFSET - 1)
                .filter(|&b| b > 0)
                .and_then(|b| usize::try_from(b).ok())?;
            let out = self
                .bus_outputs
                .get(b)
                .copied()
                .flatten()
                .or_else(|| self.plan.buses.get(b).map(|pb| pb.output))?;
            return Some(match out {
                0 => -1,
                ir::Bus::BYPASS_INSERTS => -2,
                ir::Bus::DIRECT_MAIN => 0,
                n => i32::from(n),
            });
        };
        let group = self.groups.get(g)?;
        if let Some(direct) = group.direct_out {
            return Some(if direct == 0 { -2 } else { i32::from(direct) });
        }
        match group.bus {
            0 => Some(-1),
            bus => i32::try_from(bus).ok()?.checked_add(BUS_OFFSET - 1),
        }
    }

    fn set_output_channel(&mut self, value: i32, group: i32, generic: i32) -> bool {
        let Ok(g) = usize::try_from(group) else {
            let stem = match value {
                -2 => Some(ir::Bus::BYPASS_INSERTS),
                -1 => Some(0),
                0 => Some(ir::Bus::DIRECT_MAIN),
                v => u8::try_from(v).ok().filter(|&s| s < crate::Plan::STEMS),
            };
            let b = generic
                .checked_sub(BUS_OFFSET - 1)
                .filter(|&b| b > 0)
                .and_then(|b| usize::try_from(b).ok());
            let (Some(stem), Some(b)) = (stem, b) else {
                return false;
            };
            if b >= self.plan.buses.len() {
                return false;
            }
            if self.building {
                if let Some(pb) = std::sync::Arc::make_mut(&mut self.plan).buses.get_mut(b) {
                    pb.output = stem;
                    pb.to_main = !matches!(stem, ir::Bus::BYPASS_INSERTS | ir::Bus::DIRECT_MAIN);
                }
                if let Some(ov) = self.bus_outputs.get_mut(b) {
                    *ov = None;
                }
                return true;
            }
            if let Some(ov) = self.bus_outputs.get_mut(b) {
                *ov = Some(stem);
                return true;
            }
            return false;
        };
        // Kontakt `$ENGINE_PAR_OUTPUT_CHANNEL` for a group:
        // - `-1` or `0`: default / main instrument output (`bus = 0`).
        // - `-2`: bypass instrument insert FX (`direct_out = Some(0)`).
        // - `$NI_BUS_OFFSET + 0..15`: instrument bus `0..15` (`buses[1..=16]`).
        // - `$NI_BUS_OFFSET + (-1)` (`BUS_OFFSET - 1`) or any out-of-range bus index
        //   (`>= BUS_OFFSET` beyond `self.buses.len()`): fall back to default
        //   instrument output (`bus = 0`), matching Kontakt's group routing fallback.
        // - `1..Plan::STEMS`: direct stereo output stem `n` (Kontakt "Out 2"…).
        let bus = match value {
            v if v >= BUS_OFFSET - 1 => usize::try_from(v - (BUS_OFFSET - 1))
                .ok()
                .filter(|&b| b < self.buses.len())
                .or(Some(0)),
            -1 | 0 => Some(0),
            _ => None,
        };
        if let Some(bus) = bus {
            return match self.groups.get_mut(g) {
                Some(group) => {
                    group.bus = bus;
                    group.direct_out = None;
                    self.retarget_group_chain(g, None, bus);
                    true
                }
                None => false,
            };
        }
        if value == -2 {
            if let Some(group) = self.groups.get_mut(g) {
                group.direct_out = Some(0);
                group.bus = 0;
                self.has_direct_out = true;
                self.retarget_group_chain(g, Some(0), 0);
                return true;
            }
            return false;
        }
        if value > 0
            && value < i32::from(crate::Plan::STEMS)
            && let Some(group) = self.groups.get_mut(g)
        {
            group.direct_out = u8::try_from(value).ok();
            group.bus = 0;
            self.has_direct_out = true;
            let direct = group.direct_out;
            self.retarget_group_chain(g, direct, 0);
            return true;
        }
        false
    }

    /// Keeps a group's cached effect chain attached while changing its bus or
    /// direct output. A chain shared with other groups is never repointed; the
    /// group switches to its preallocated private twin instead (no allocation
    /// on the audio thread).
    fn retarget_group_chain(&mut self, group: usize, direct: Option<u8>, bus: usize) {
        let Some(mut chain_idx) = self
            .group_chain
            .get(group)
            .copied()
            .flatten()
            .map(usize::from)
        else {
            return;
        };
        let exclusive = self.chains.get(chain_idx).is_some_and(|chain| {
            chain.owner() == Some(group)
                || self
                    .group_chain
                    .iter()
                    .flatten()
                    .filter(|&&c| usize::from(c) == chain_idx)
                    .count()
                    == 1
        });
        if !exclusive
            && let Some(private) = self
                .group_private
                .get(group)
                .copied()
                .flatten()
                .map(usize::from)
        {
            chain_idx = private;
            if let Some(slot) = self.group_chain.get_mut(group) {
                *slot = Some(u16::try_from(private).unwrap_or(u16::MAX));
            }
        }
        let graph_mode = self.graph_groups();
        if let Some(chain) = self.chains.get_mut(chain_idx) {
            chain.direct_out = direct;
            chain.bus = bus;
            chain.to_graph_group = direct.is_none() && graph_mode && chain.graph_group.is_some();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn set_mod_or_envelope(
        &mut self,
        par: EnginePar,
        value: i32,
        x: f64,
        unit: Option<ir::Rate>,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let (rate, tempo) = (self.rate, self.tempo);
        if matches!(
            par,
            EnginePar::FollowerAttack
                | EnginePar::FollowerRelease
                | EnginePar::FollowerGainBoost
                | EnginePar::FollowerAdaption
        ) {
            let Ok(g_idx) = usize::try_from(group) else {
                return false;
            };
            let Some(g) = self.groups.get_mut(g_idx) else {
                return false;
            };
            let Some(idx) = g.follower_index(slot) else {
                return false;
            };
            let Some(f) = g.followers.get_mut(idx) else {
                return false;
            };
            if !set_follower_par(f, par, x) {
                return false;
            }
            let u = *f;
            let settings = kontra_dsp::dynamics::EnvelopeFollowerSettings {
                attack_ms: u.attack_ms,
                release_ms: u.release_ms,
                adaption_ms: u.adaption_ms,
                gain_db: u.gain_db,
            };
            for slot in self.voices.iter_mut().take(self.live_end) {
                if slot.voice.is_active()
                    && self
                        .plan
                        .zones
                        .get(slot.zone)
                        .is_some_and(|z| z.group as usize == g_idx)
                    && let Some(live) = slot.followers.get_mut(idx)
                {
                    live.set(settings);
                }
            }
            return true;
        }
        let Some(g) = self.group_mut(group) else {
            return false;
        };
        if let Some(handled) = set_mod_par(g, par, value, x, unit, rate, tempo, slot, generic) {
            if handled && let Ok(gid) = u32::try_from(group) {
                if par == EnginePar::EnvAhd || par.env_unit_index().is_some() {
                    self.refresh_group_envelopes(gid);
                } else {
                    self.refresh_group_voices(gid as usize);
                }
            }
            return handled;
        }
        let mut updated = false;
        if let (Some((i, stage)), Some(stages)) =
            (stage_point(par), routed_envelope(g, slot).map(|e| e.stages))
        {
            if !stages {
                return true;
            }
            if let Some(p) = routed_index(g, slot)
                .and_then(|n| g.envelopes.get_mut(n))
                .and_then(|e| e.points.get_mut(i))
            {
                match par {
                    EnginePar::Sustain => p.level = CUBE.eval_f64(x) as f32,
                    EnginePar::AttackCurve => p.curve = attack_shape(x),
                    _ => p.ms = stage.eval_f64(x) as f32,
                }
                updated = true;
            }
        }
        if !is_amp_slot(g, slot) || !kontra_behaviour::mod_pars::is_amp_stage(par) {
            return updated;
        }
        if set_amp_stage(&mut g.envelope, par, x, rate)
            && let Ok(group_id) = u32::try_from(group)
        {
            self.refresh_group_envelopes(group_id);
        }
        true
    }

    fn refresh_group_envelopes(&mut self, group_id: u32) {
        let mut next = self.first_group_slot(group_id as usize);
        while next < self.live_end {
            let i = next;
            next = self.group_slots.next(i);
            let target = self.voices.get(i).and_then(|slot| {
                let zone = slot
                    .voice
                    .is_active()
                    .then(|| self.plan.zones.get(slot.zone))
                    .flatten()?;
                let n = (zone.group == group_id)
                    .then(|| slot.note.and_then(|note| self.notes.get(note)))
                    .flatten()?;
                Some(self.envelope(zone, n, crate::modulators::Age::at_start(slot.start_frame)))
            });
            if let (Some(env), Some(slot)) = (target, self.voices.get_mut(i)) {
                slot.voice.update_envelope(env);
            }
        }
    }

    pub(crate) fn set_amp_envelope(&mut self, group: i32, params: [f32; 8]) -> bool {
        let rate = self.rate;
        let Some(g) = self.group_mut(group) else {
            return false;
        };
        set_group_amp_envelope(g, rate, params);
        true
    }

    pub(crate) fn set_envelope_point(
        &mut self,
        group: i32,
        index: i32,
        point: i32,
        to: ir::Breakpoint,
    ) -> bool {
        self.group_mut(group)
            .is_some_and(|g| set_group_envelope_point(g, index, point, to))
    }

    pub(crate) fn set_lfo(
        &mut self,
        group: i32,
        index: i32,
        wave: Option<ir::Wave>,
        rate: Option<ir::Rate>,
        clock: Option<ir::Clock>,
    ) -> bool {
        self.group_mut(group)
            .is_some_and(|g| set_group_lfo(g, index, wave, rate, clock))
    }

    pub(crate) fn set_controller(&mut self, controller: i32, value: i32) {
        let Ok(cc) = u8::try_from(controller) else {
            return;
        };
        if self.running.is(Kind::Controller) && self.running.controller() == cc {
            self.running.set_own = true;
        }
        if cc == crate::midi::VCC_PITCH_BEND {
            let bend = value.clamp(-8192, 8191) as f32 / 8192.0;
            for ch in (0u8..).take(kontra_behaviour::CHANNELS) {
                self.behaviour.set_bend(ch, bend);
            }
            self.refresh_all(None);
            return;
        }
        let Ok(value) = u8::try_from(value.clamp(0, 127)) else {
            return;
        };
        for ch in self.cc_values.iter_mut() {
            if let Some(v) = ch.get_mut(usize::from(cc)) {
                *v = value;
            }
        }
        for (slot, script) in (0u8..).zip(&self.plan.scripts) {
            for link in script.links.iter().filter(|l| l.cc == cc) {
                if self.linked.len() < self.linked.capacity() {
                    self.linked.push_back((slot, link.id, link.value(value)));
                } else {
                    self.stats.events_refused += 1;
                }
            }
        }
        if cc == crate::midi::VCC_MONO_AT {
            for ch in (0u8..).take(kontra_behaviour::CHANNELS) {
                self.behaviour.set_pressure(ch, value);
            }
            self.refresh_all(None);
        } else if cc < 128 {
            for ch in (0u8..).take(kontra_behaviour::CHANNELS) {
                self.behaviour.set_cc(ch, cc, value);
            }
            self.refresh_all(Some(cc));
        }
    }

    pub(crate) fn refresh_all(&mut self, cc: Option<u8>) {
        if !self.is_tracing() && (self.in_dispatch || self.running.context.is_some()) {
            match cc {
                None => self.deferred_refresh_all = true,
                Some(c) if c < 128 => self.deferred_refresh_cc |= 1u128 << c,
                Some(_) => self.deferred_refresh_all = true,
            }
            return;
        }
        self.refresh_voices(cc, |_, _| true);
    }

    pub(crate) fn flush_deferred_refreshes(&mut self) {
        if self.deferred_refresh_all {
            self.deferred_refresh_all = false;
            self.deferred_refresh_cc = 0;
            self.refresh_voices(None, |_, _| true);
        } else if self.deferred_refresh_cc != 0 {
            let mask = self.deferred_refresh_cc;
            self.deferred_refresh_cc = 0;
            if mask.count_ones() == 1 {
                let cc = mask.trailing_zeros() as u8;
                self.refresh_voices(Some(cc), |_, _| true);
            } else {
                self.refresh_voices_cc_mask(mask);
            }
        }
    }

    fn get_special_par(&mut self, key: u32, group: i32, slot: i32, generic: i32) -> Option<i32> {
        use kontra_behaviour::engine_pars as ep;
        if key == ep::PAR_VOICE_GROUP {
            let g = usize::try_from(group).ok()?;
            if let Some(vg) = self.group_voice_group.get(g).copied().flatten() {
                return Some(vg);
            }
            let has_held = self
                .groups
                .get(g)
                .is_some_and(|gr| gr.held.iter().any(|h| i32::from(h.0) == slot && h.1 == key));
            if has_held {
                return None;
            }
            return self
                .plan
                .zones
                .iter()
                .find(|z| z.group as usize == g)
                .map(|z| z.voice_group.map_or(-1, |v| v as i32));
        }
        if key == ep::PAR_MIDI_CHANNEL {
            let s = self.script_at(slot);
            return Some(self.script_channel(s).map_or(-1, i32::from));
        }
        if let Some(e) = self.effect_ref(group, slot, generic)
            && let Some(v) = ep::get_effect_special(e, key)
        {
            return Some(v);
        }
        None
    }

    fn set_special_par(
        &mut self,
        key: u32,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<bool> {
        use kontra_behaviour::engine_pars as ep;
        if key == ep::PAR_VOICE_GROUP {
            let Some(slot_vg) = usize::try_from(group)
                .ok()
                .and_then(|g| self.group_voice_group.get_mut(g))
            else {
                return Some(false);
            };
            *slot_vg = Some(value);
            return Some(true);
        }
        if key == ep::PAR_MIDI_CHANNEL {
            let s = self.script_at(slot);
            self.set_script_channel(s, u8::try_from(value).ok().filter(|&c| c < 64));
            return Some(true);
        }
        if let Some(e) = self.effect_mut(group, slot, generic)
            && ep::set_effect_special(e, key, value)
        {
            self.refresh_all(None);
            return Some(true);
        }
        None
    }
    /// The script a caller means by `slot`: a callback counts its instrument's
    /// slots, the rack counts places in the plan.
    fn script_at(&self, slot: i32) -> u8 {
        let own = self.running.slot;
        if self.running.context.is_some() {
            return self.plan.script_index(slot, own);
        }
        u8::try_from(slot).unwrap_or(own)
    }

    /// Directly sets a pre-resolved [`EnginePar`] (used by rack multi-script bridging).
    pub fn set_resolved_engine_par(
        &mut self,
        par: EnginePar,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        self.set_resolved_engine_par_with(None, par, value, group, slot, generic)
    }

    /// Directly sets a pre-resolved [`EnginePar`] using an explicit caller `script`
    /// table for knob-law, reverb, and modulation lookups (falling back to the target
    /// engine's own script when `script` is `None`).
    pub fn set_resolved_engine_par_with(
        &mut self,
        script: Option<&crate::ScriptPlan>,
        par: EnginePar,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let updated = self.apply_resolved_engine_par(script, par, value, group, slot, generic);
        if updated && self.running.context.is_none() {
            self.fire_ui_update();
        }
        updated
    }

    /// Directly reads a pre-resolved [`EnginePar`] (used by rack multi-script bridging).
    pub fn get_resolved_engine_par(
        &mut self,
        par: EnginePar,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<i32> {
        self.get_resolved_engine_par_with(None, par, group, slot, generic)
    }

    /// Formats a readout string for a pre-resolved [`EnginePar`] (used by multi-script bridging).
    pub fn format_resolved_engine_par(
        &mut self,
        par: EnginePar,
        group: i32,
        slot: i32,
        generic: i32,
        out: &mut kontra_vm::Text,
    ) -> bool {
        self.format_resolved_engine_par_with(None, par, group, slot, generic, out)
    }

    /// Formats a readout string for a pre-resolved [`EnginePar`] using an explicit caller `script`.
    pub fn format_resolved_engine_par_with(
        &mut self,
        script: Option<&crate::ScriptPlan>,
        par: EnginePar,
        group: i32,
        slot: i32,
        generic: i32,
        out: &mut kontra_vm::Text,
    ) -> bool {
        let Some(raw) = self.get_resolved_engine_par_with(script, par, group, slot, generic) else {
            return false;
        };
        let x = f64::from(raw.clamp(0, 1_000_000)) / 1e6;
        match par {
            EnginePar::Volume => {
                let gain =
                    CUBE.eval_unclamped_f64(f64::from(raw.max(0)) / ir::common::UNITY_VOLUME);
                let db = if gain <= 0.0 {
                    f64::NEG_INFINITY
                } else {
                    20.0 * gain.log10()
                };
                if db.is_finite() {
                    out.push_fmt(format_args!("{db:.1} dB"));
                } else {
                    out.push_fmt(format_args!("-oo dB"));
                }
                true
            }
            EnginePar::Pan => {
                let p = ((x * 2.0 - 1.0) * 100.0).round() as i32;
                if p < 0 {
                    out.push_fmt(format_args!("{}L", -p));
                } else if p > 0 {
                    out.push_fmt(format_args!("{p}R"));
                } else {
                    out.push_fmt(format_args!("C"));
                }
                true
            }
            EnginePar::EffectBypass => {
                out.push_fmt(format_args!("{}", if raw != 0 { "On" } else { "Off" }));
                true
            }
            _ => {
                out.push_fmt(format_args!("{raw}"));
                true
            }
        }
    }
}

fn slot_at(group: i32, slot: i32, generic: i32) -> Option<(ir::RackAt, u8)> {
    Some((
        crate::knobs::rack_at(group, generic)?,
        u8::try_from(slot).ok()?,
    ))
}

pub(crate) fn placed(at: i32, index: i32) -> (i32, i32) {
    match at {
        0 => (index, -1),
        1 => (-1, (BUS_OFFSET - 1).saturating_add(index)),
        _ => (-1, 1),
    }
}
#[cfg(test)]
mod tests {
    use kontra_ir as ir;

    use super::in_unit;

    #[test]
    fn kt13f_lfo_unit_conversion_uses_host_tempo_not_hardcoded_120_bpm() {
        assert_eq!(
            in_unit(ir::Rate::Beats(1.0), ir::Rate::Hz(1.0), 60.0),
            ir::Rate::Hz(1.0)
        );
        assert_eq!(
            in_unit(ir::Rate::Hz(1.0), ir::Rate::Beats(1.0), 60.0),
            ir::Rate::Steps {
                beats: 1.0,
                count: 1.0
            }
        );
        assert_eq!(
            in_unit(ir::Rate::Beats(1.0), ir::Rate::Hz(1.0), 240.0),
            ir::Rate::Hz(4.0)
        );
        assert_eq!(
            in_unit(ir::Rate::Hz(1.0), ir::Rate::Beats(1.0), 240.0),
            ir::Rate::Steps {
                beats: 1.0,
                count: 4.0
            }
        );
    }

    #[test]
    fn read_only_par_queries_do_not_dirty_group_moved() -> Result<(), Box<dyn std::error::Error>> {
        use std::sync::Arc;

        use crate::{Engine, Plan};

        let store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT)?;
        let mut plan = Plan::new(Vec::new(), 16);
        let mut g = crate::plan::Group::standard();
        g.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Eq([ir::Bell::FLAT; 4]),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.groups = vec![g];
        let mut engine = Engine::new(Arc::new(plan), store.client(), 48_000);
        assert!(!engine.groups_moved);
        assert!(engine.group_moved.iter().all(|&m| !m));

        // Read-only slot/effect/par queries must NEVER mark group_moved.
        assert!(engine.slot_ref(0, 0, -1).is_some());
        assert!(engine.effect_ref(0, 0, -1).is_some());
        assert!(engine.effect_mut_untracked(0, 0, -1).is_some());
        for par in [
            crate::EnginePar::EffectBypass,
            crate::EnginePar::SlotKind,
            crate::EnginePar::EffectSubtype,
        ] {
            let _ = engine.get_resolved_engine_par_with(None, par, 0, 0, -1);
        }
        assert!(
            !engine.groups_moved && engine.group_moved.iter().all(|&m| !m),
            "read-only par queries must not dirty group_moved/groups_moved"
        );

        // An actual write via effect_mut MUST mark group 0 dirty.
        assert!(engine.effect_mut(0, 0, -1).is_some());
        assert!(engine.groups_moved);
        assert_eq!(engine.group_moved.first().copied(), Some(true));
        Ok(())
    }
}
